//! The `files_changed` artifact of `steps/v1`: the files this run changed, with their line counts, so
//! that a client can say what a run did without reading the repository.
//!
//! One artifact for the whole run, replaced at every push: it is read from git (each repository's
//! commits since the run began there), never from what the model says. It is a courtesy: when git
//! cannot tell, the push stands and nothing is said.

use adam::prelude::*;
use adam_runtime::Artifact;
use adam_workspace::{FileChange, FileStatus, Slot, Worktree};
use serde_json::{Map, Value, json};

use super::ToolEnv;
use super::notes::RunNotes;

/// The artifact's name, by which a client reads it, and its id: a run has one, the newest.
pub const FILES_CHANGED_ARTIFACT: &str = "files_changed";

/// The most files listed, and the longest path: the contract's bounds. The others are counted.
const MAX_FILES: usize = 200;
const MAX_PATH_BYTES: usize = 1024;

/// Note in `notes` the commit the run's work in this slot begins at, once: asked before the first
/// push, because publishing moves the branch a run continues.
pub(super) async fn note_start(notes: &mut RunNotes, wt: &Worktree) {
    if notes.starts.contains_key(wt.dir()) {
        return;
    }
    match wt.start_commit().await {
        Ok(Some(start)) => {
            notes.starts.insert(wt.dir().to_owned(), start);
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "the commit the run began at is not known"),
    }
}

/// The files the run changed, in every repository it pushed to. With more than one repository a
/// path begins with its slot's name.
pub(super) async fn files_changed(
    env: &ToolEnv,
    ctx: &ToolCtx,
    notes: &RunNotes,
) -> Option<Artifact> {
    let workspace = env
        .workspaces
        .run(&ctx.workspace_run_id().to_string())
        .ok()?;
    let slots = workspace.slots_in_join_order().await.ok()?;
    let mut changed: Vec<(String, Vec<FileChange>)> = Vec::new();
    for wt in slots.iter().filter_map(Slot::worktree) {
        let Some(start) = notes.starts.get(wt.dir()) else {
            continue;
        };
        match wt.changes_since(start).await {
            Ok(files) if files.is_empty() => {}
            Ok(files) => changed.push((wt.dir().to_owned(), files)),
            Err(e) => tracing::warn!(error = %e, "the files the run changed are not known"),
        }
    }
    let mut data = data_of(&changed)?;
    env.redactor.scrub_value(&mut data);
    Some(
        Artifact::new(
            FILES_CHANGED_ARTIFACT,
            Some("application/json".into()),
            data,
        )
        .with_id(FILES_CHANGED_ARTIFACT),
    )
}

/// `{"files": [{path, status, added?, removed?, from?}], "more"?}`; none when nothing can be listed.
fn data_of(changed: &[(String, Vec<FileChange>)]) -> Option<Value> {
    let several = changed.len() > 1;
    let mut files = Vec::new();
    let mut more = 0_u32;
    for (slot, changes) in changed {
        let place = |path: &str| {
            let path = if several {
                format!("{slot}/{path}")
            } else {
                path.to_owned()
            };
            (path.len() <= MAX_PATH_BYTES && !path.chars().any(char::is_control)).then_some(path)
        };
        for change in changes {
            let Some(path) = place(&change.path).filter(|_| files.len() < MAX_FILES) else {
                more = more.saturating_add(1);
                continue;
            };
            let mut file = Map::new();
            file.insert("path".into(), json!(path));
            file.insert("status".into(), json!(word(change.status)));
            for (name, lines) in [("added", change.added), ("removed", change.removed)] {
                if let Some(lines) = lines {
                    file.insert(name.into(), json!(lines));
                }
            }
            if let Some(from) = change.from.as_deref().and_then(place) {
                file.insert("from".into(), json!(from));
            }
            files.push(Value::Object(file));
        }
    }
    if files.is_empty() {
        return None;
    }
    let mut data = json!({ "files": files });
    if more > 0 {
        data["more"] = json!(more);
    }
    Some(data)
}

/// The contract's word for a change: four, so a file that became a link is `modified`.
fn word(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Added | FileStatus::Untracked | FileStatus::Copied => "added",
        FileStatus::Deleted => "deleted",
        FileStatus::Renamed => "renamed",
        _ => "modified",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(name: &str, paths: impl IntoIterator<Item = String>) -> (String, Vec<FileChange>) {
        let changes = paths
            .into_iter()
            .map(|path| FileChange {
                path,
                status: FileStatus::Modified,
                from: None,
                added: Some(1),
                removed: None,
            })
            .collect();
        (name.to_owned(), changes)
    }

    #[test]
    fn a_long_list_is_cut_and_the_rest_is_counted() {
        let odd = ["bad\nname".to_owned(), "x".repeat(MAX_PATH_BYTES + 1)];
        let paths = odd.into_iter().chain((0..250).map(|i| format!("f{i}")));
        let data = data_of(&[slot("app", paths)]).unwrap();
        assert_eq!(data["files"].as_array().unwrap().len(), MAX_FILES);
        assert_eq!(
            data["files"][0],
            json!({"path": "f0", "status": "modified", "added": 1})
        );
        assert_eq!(data["more"], 52);
        assert!(data_of(&[slot("app", ["bad\0".to_owned()])]).is_none());
        assert!(data_of(&[]).is_none());
    }

    #[test]
    fn with_several_repositories_a_path_names_its_own() {
        let two = [slot("app", ["a.rs".into()]), slot("lib", ["a.rs".into()])];
        let data = data_of(&two).unwrap();
        assert_eq!(data["files"][0]["path"], "app/a.rs");
        assert_eq!(data["files"][1]["path"], "lib/a.rs");
        assert!(data.get("more").is_none());
    }
}
