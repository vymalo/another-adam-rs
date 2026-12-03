//! `share_file { path, repo?, name? }`: show the person a file the coder made.
//!
//! The coder writes things a person wants to look at or keep: a chart, an export, a report. A reply
//! cannot hold them (text, cards and diagrams only), and pasting a file's contents into a reply is
//! worse than useless for an image. This tool reads **one file of the workspace** and returns it as
//! a *file artifact* ([`Artifact::file`], [ADR 0012](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0012-files-as-a2a-artifacts.md)):
//! the A2A server serves it as a `raw` part with the media type and the filename, and the
//! orchestration layer keeps it and shows it.
//!
//! # What is shared
//!
//! * The path is confined exactly as `read_file`'s is (`open_for_read` of `files`): relative to the root of
//!   the slot, no `..`, nothing inside `.git`, and a symlink is followed only while it stays inside
//!   the worktree; the file is opened relative to the slot's directory as the coder opened it, so a
//!   slot or a directory swapped for a link while the tool works is not followed. The files are the
//!   workspace's, so what a command produced in a run pod is there like
//!   any other file.
//! * It must be a regular file of at most [`MAX_ARTIFACT_FILE_BYTES`] (4 MiB). A bigger one is a
//!   result for the model, who can shrink it or say so. A run may also share only so many bytes in
//!   all (`MAX_RUN_FILE_BYTES`): the agent loop enforces that.
//! * The bytes are read once, up to the cap plus one, so a file that grows under the call is still
//!   refused rather than cut. The values the redactor knows are scrubbed out of a text file (a
//!   file the coder wrote from a command's output may hold a token).
//!
//! # The media type
//!
//! From the extension, and **checked against the bytes for images**: a `.png` must start with the PNG
//! signature, a `.svg` must hold an `<svg` element, and so on. A file whose extension and bytes
//! disagree (a PNG named `.txt`, a text file named `.png`) and a file with an extension this table
//! does not know are `application/octet-stream`: the person can still download it, nothing
//! renders it. A file with no known extension whose bytes are an image is that image.
//!
//! # What the model is told
//!
//! One line, [`Artifact::shared_line`], the same for every source of a shared file: `Shared
//! chart.svg (1.2 KiB, image/svg+xml).` and, for an image only, how to use it: inline in the answer
//! by name (`![description](chart.svg)`), by its SHA-256 as the picture of an `ask_user` option, and
//! by the same SHA-256 in a `show` `Image` block.
//! The bytes go only into the artifact; they are never in the model's history (the loop records a
//! tool's `content` and the artifact's size, nothing else).
//!
//! # A file over the inline threshold
//!
//! A file larger than the threshold `uploads/v1` serves (`ToolEnv::inline_upload_threshold`: the
//! agent folder's `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB) is
//! **not** put in the artifact. The tool asks the thread tools for a presigned slot, `PUT`s the bytes
//! to the bucket and returns an artifact that names the `uploadId` and carries no bytes
//! ([`Artifact::upload_ref`]); the journal, the step's output and the final output never hold them.
//! The inline form is never larger than [`MAX_ARTIFACT_FILE_BYTES`], so with the default threshold
//! a file between 4 and 10 MiB is uploaded too when it can be.
//!
//! It can be only when a message of the conversation **activated** `uploads/v1` and the run holds a
//! thread-tools grant. Without them a file over the inline limit is **refused** with a sentence the
//! model reads; it is never put inline, and a refused upload (the orchestrator's `too_large`,
//! `over_limit`, ..., or a bucket that says no) is the same kind of result. Text the process
//! hides is scrubbed out of a text file **before** it is hashed and sent. A file is held in memory
//! while it goes: at most `MAX_UPLOADED_FILE_BYTES` (256 MiB).
//!
//! # Retry safety
//!
//! A repeat reads the file again and returns the same artifact (the artifact's id follows its
//! bytes), which a subscriber sees once.

use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use adam::prelude::*;
use adam_runtime::{Artifact, MAX_ARTIFACT_FILE_BYTES, checked_media_type, human_size};
use adam_workspace::SlotDir;

use super::files::open_for_read;
use super::{Outcome, ToolEnv, non_empty, notes_error};

/// The most a file sent by reference may be: the uploader holds the bytes in memory while it
/// hashes and sends them, so the coder's own ceiling is the one the inline threshold may be set to
/// (256 MiB), whatever the orchestrator would take.
const MAX_UPLOADED_FILE_BYTES: u64 = adam_a2a::UPLOADS_INLINE_MAX_BYTES_CEILING;

/// Longest name of a shared file's artifact, in characters.
const MAX_NAME_CHARS: usize = 120;

/// A file read for sharing.
#[derive(Debug)]
struct Shared {
    /// The artifact's name.
    name: String,
    /// The name the file is saved under.
    filename: String,
    media_type: String,
    bytes: Vec<u8>,
}

/// Share a file of your worktree with the person, so that they can see it or download it: an
/// image, a chart, an export, a report, a log, anything they asked for as a result that is a file
/// rather than words. Make the file first (write_file, or a command that produces it), then share
/// it with its `path` relative to the root of the worktree. Do not use it for what fits in your
/// answer (a few lines or a short table: write them there), for a file that goes into the pull
/// request (the person reads it there), or to arrange things on the screen (that is `show`). The
/// person gets the file in the conversation: an image is drawn, any other file has its name, its
/// size and a download. Do not paste its contents into your reply, and say in a sentence what it
/// is. For an image the result gives its sha256: `show` draws it in an `Image` block, and an
/// `ask_user` option can carry it as its picture. The file may be at most 4 MiB, and a task may
/// share at most 6 MiB in all. Nothing inside `.git`, and nothing that a symlink leads out of the
/// worktree to, can be shared. Share a file again after you change it. Example: {"path":
/// "out/latency.svg", "name": "Latency by release"}.
#[tool(
    label = "Share a file",
    icon = "file",
    parallel = "read",
    path = "path"
)]
pub async fn share_file(
    env: State<ToolEnv>,
    ctx: &ToolCtx,
    /// Path of the file, relative to the root of the worktree (no `..`, nothing inside `.git`)
    path: String,
    /// The slot the file is in: its name, or the repository's address. Leave out when the workspace has one.
    repo: Option<String>,
    /// What the person sees it called. Leave out to use the file's own name.
    name: Option<String>,
) -> Outcome {
    let Some(path) = non_empty(&path) else {
        return Ok(ToolOutput::error("path is required"));
    };
    let slot = match env.slot_to_read(ctx, repo.as_deref()).await {
        Ok(slot) => slot,
        Err(outcome) => return outcome,
    };
    ctx.emit_progress(format!("sharing {path} ({})", slot.dir()))
        .await;
    let threshold = env.inline_upload_threshold;
    // The most that may go inline: the threshold, and never more than an artifact can hold.
    let inline_max = threshold.min(MAX_ARTIFACT_FILE_BYTES as u64);
    let access = env.ui.upload_access(ctx.context_map());
    // What is read: up to the inline limit, and, when a slot can be asked for, up to what it takes.
    let read_cap = match &access {
        Ok(access) => inline_max.max(
            access
                .max_bytes()
                .map_or(MAX_UPLOADED_FILE_BYTES, |m| m.min(MAX_UPLOADED_FILE_BYTES)),
        ),
        Err(_) => inline_max,
    };
    let (root, rel, name) = (
        Arc::clone(slot.root()),
        path.to_owned(),
        name.as_deref().and_then(non_empty).map(str::to_owned),
    );
    let read = tokio::task::spawn_blocking(move || {
        share_in_capped(&root, &rel, name.as_deref(), read_cap)
    })
    .await
    .map_err(|e| ToolError::Transient(format!("the read was interrupted: {e}")))?;
    let shared = match read {
        Ok(shared) => shared,
        Err(ShareError::Refused(reason)) => return Ok(ToolOutput::error(reason)),
        Err(ShareError::TooLarge(len)) => {
            return Ok(ToolOutput::error(match &access {
                Ok(_) => too_large_to_upload(path, len, read_cap),
                Err(why) if threshold < MAX_ARTIFACT_FILE_BYTES as u64 => format!(
                    "`{path}` is {len} bytes: too large to share inline (over {threshold} bytes) \
                     and uploads are not available ({why}). Make it smaller or tell the person \
                     it is too big to share"
                ),
                Err(_) => too_large(path.trim(), len),
            }));
        }
    };
    let artifact = if shared.bytes.len() as u64 <= inline_max {
        // The name or the type may still be refused by the artifact (a filename with a `:` or a
        // control character).
        match Artifact::file(
            shared.name,
            shared.media_type,
            shared.filename,
            shared.bytes,
        ) {
            Ok(artifact) => artifact,
            Err(e) => return Ok(ToolOutput::error(e.to_string())),
        }
    } else {
        // Over the threshold: by reference, or not at all. `access` is `Ok` here, for the read
        // went past the inline limit only when a slot could be asked for.
        let Ok(access) = &access else {
            return Ok(ToolOutput::error(
                "the file is too large to share inline and uploads are not available",
            ));
        };
        match upload(&env, ctx, access, shared).await {
            Ok(done) => done,
            Err(refused) => return Ok(ToolOutput::error(refused)),
        }
    };
    let line = match &artifact.file {
        Some(_) => artifact.shared_line(),
        None => by_reference_line(&artifact),
    };
    // The run delivered something: a scratch run that ends here may complete without a pull
    // request (`CoderAgent`). Noted once however often the file is shared. In the notes of the
    // run that shares, not of its root: a subagent's file stays on the subagent's run and the
    // person never gets it, so it delivers nothing for the root.
    let run = ctx.run_id().to_string();
    // Only what is shared from a slot the run works in is a result of its own: a file of a reference
    // is somebody else's, however it reaches the person. Through `update`: `share_file` runs beside
    // other calls of its turn that write the notes.
    if slot.writable() {
        let shared = format!("{}/{}", slot.dir(), path);
        env.notes
            .update(&run, |notes| notes.record_shared(&shared))
            .await
            .map_err(|e| notes_error(&e))?;
    }
    Ok(ToolOutput::text(line).with_artifact(artifact))
}

/// Why a file could not be read for sharing.
#[derive(Debug)]
enum ShareError {
    /// The file is this many bytes, over the cap it was read under.
    TooLarge(u64),
    /// Anything else, as the model is told.
    Refused(String),
}

/// Send `shared` to the bucket by reference and make the artifact that names it.
///
/// Text the process hides is scrubbed out of a text file first (the tool's own wrapper scrubs the
/// artifacts it returns, and this one holds no bytes), so the hash, the size and the object are
/// the scrubbed file's. A refusal, in any of its forms, is the sentence the model reads: **never**
/// a fallback to inline.
async fn upload(
    env: &ToolEnv,
    ctx: &ToolCtx,
    access: &adam_ui::UploadAccess,
    shared: Shared,
) -> Result<Artifact, String> {
    let Shared {
        name,
        filename,
        media_type,
        mut bytes,
    } = shared;
    if let Ok(text) = std::str::from_utf8(&bytes).map(str::to_owned) {
        bytes = env.redactor.scrub_values(text).into_bytes();
    }
    let request = adam_ui::UploadRequest::for_bytes(&filename, &media_type, &bytes);
    ctx.emit_progress(format!(
        "uploading {filename} ({})",
        human_size(bytes.len())
    ))
    .await;
    let uploaded = tokio::select! {
        biased;
        () = ctx.cancelled() => return Err("the upload was cancelled".to_owned()),
        done = env.ui.upload(access, &request, bytes) => done,
    }
    .map_err(|e| {
        let why = match &e {
            adam_ui::UploadError::Refused { code, message } => format!("{message} ({code})"),
            other => other.to_string(),
        };
        format!(
            "`{filename}` was not uploaded, so it is not shared: {why}. It is too large to share \
             inline, so there is no other way to share it; make it smaller or tell the person"
        )
    })?;
    Artifact::upload_ref(name, media_type, filename, uploaded.upload_id).map_err(|e| e.to_string())
}

/// What the model is told of a file sent by reference.
fn by_reference_line(artifact: &Artifact) -> String {
    match adam_runtime::upload_ref_of(artifact.mime_type.as_deref(), &artifact.data) {
        Some(upload) => format!(
            "Shared {} ({}) by upload: the file is in the conversation's file store and the \
             person gets it as a download.",
            upload.filename, upload.media_type
        ),
        None => format!("Shared {}.", artifact.name),
    }
}

fn too_large_to_upload(shown: &str, len: u64, cap: u64) -> String {
    format!(
        "`{}` is {len} bytes, over the {cap} bytes an upload may be here: make it smaller \
         (compress or split it) or tell the person it is too big to share",
        shown.trim()
    )
}

/// Read `rel` under `root` for sharing, or the reason the model is told: a file of at most
/// [`MAX_ARTIFACT_FILE_BYTES`].
#[cfg(test)]
fn share_in(root: &SlotDir, rel: &str, name: Option<&str>) -> Result<Shared, String> {
    share_in_capped(root, rel, name, MAX_ARTIFACT_FILE_BYTES as u64).map_err(|e| match e {
        ShareError::TooLarge(len) => too_large(rel.trim(), len),
        ShareError::Refused(reason) => reason,
    })
}

/// [`share_in`] for a file of at most `cap` bytes.
fn share_in_capped(
    root: &SlotDir,
    rel: &str,
    name: Option<&str>,
    cap: u64,
) -> Result<Shared, ShareError> {
    let shown = rel.trim();
    let (file, meta) = open_for_read(root, rel).map_err(ShareError::Refused)?;
    if meta.is_dir() {
        return Err(ShareError::Refused(format!(
            "`{shown}` is a directory: share one file (make an archive of it first, with a \
             command, if the person needs the whole directory)"
        )));
    }
    if !meta.is_file() {
        return Err(ShareError::Refused(format!(
            "`{shown}` is not a regular file"
        )));
    }
    if meta.size() > cap {
        return Err(ShareError::TooLarge(meta.size()));
    }
    // Read one byte more than the cap: a file that grew after `fstat` is refused, not cut.
    let mut bytes = Vec::with_capacity(usize::try_from(meta.size()).unwrap_or(0));
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ShareError::Refused(format!("cannot read `{shown}`: {e}")))?;
    if bytes.len() as u64 > cap {
        return Err(ShareError::TooLarge(bytes.len() as u64));
    }

    // The name the person sees is the one the model gave the path, not the target of a link.
    let filename = Path::new(shown.trim_end_matches('/'))
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = match name {
        Some(name) => clean_name(name),
        None => clean_name(&filename),
    };
    Ok(Shared {
        media_type: media_type_of(&filename, &bytes),
        name,
        filename,
        bytes,
    })
}

fn too_large(shown: &str, len: u64) -> String {
    format!(
        "`{shown}` is {len} bytes, over the limit of {MAX_ARTIFACT_FILE_BYTES} bytes (4 MiB) for a \
         shared file: make it smaller (compress or resize it, or split it) or tell the person it is \
         too big to share"
    )
}

/// `name` without control characters, at most [`MAX_NAME_CHARS`] characters.
fn clean_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The media type of the file called `filename` with `bytes` (see the [module docs](self#the-media-type)):
/// the type its extension names, checked against its bytes by `adam_runtime::checked_media_type`.
pub(crate) fn media_type_of(filename: &str, bytes: &[u8]) -> String {
    let by_name = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .and_then(|e| by_extension(&e.to_ascii_lowercase()));
    checked_media_type(by_name, bytes)
}

/// The media type of a file by its extension (lowercase, no dot), when this table knows it.
fn by_extension(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "json" => "application/json",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "tar" => "application/x-tar",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// [`super::share_in`] for the slot at `root`, opened here: the check and the hold of the tool.
    fn share_in(root: &Path, rel: &str, name: Option<&str>) -> Result<Shared, String> {
        let root = SlotDir::open(root)
            .map_err(|e| format!("the worktree's directory is not a plain directory: {e}"))?;
        super::share_in(&root, rel, name)
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const SVG: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>";

    #[test]
    fn the_media_type_follows_the_extension_and_the_bytes_must_agree_for_images() {
        for (name, bytes, expected) in [
            ("chart.png", PNG, "image/png"),
            ("CHART.PNG", PNG, "image/png"),
            ("photo.jpg", b"\xFF\xD8\xFF\xE0 jfif", "image/jpeg"),
            ("photo.jpeg", b"\xFF\xD8\xFF\xDB", "image/jpeg"),
            ("anim.gif", b"GIF89a....", "image/gif"),
            ("pic.webp", b"RIFF\x10\0\0\0WEBPVP8 ", "image/webp"),
            ("logo.svg", SVG, "image/svg+xml"),
            ("report.pdf", b"%PDF-1.7", "application/pdf"),
            ("notes.md", b"# hi\n", "text/markdown"),
            ("data.csv", b"a,b\n1,2\n", "text/csv"),
            ("out.json", b"{}", "application/json"),
            ("a.txt", b"plain", "text/plain"),
            ("a.html", b"<p>hi</p>", "text/html"),
        ] {
            assert_eq!(media_type_of(name, bytes), expected, "{name}");
        }
    }

    #[test]
    fn an_svg_may_start_with_a_declaration_a_doctype_and_comments() {
        let svg = b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"x\" \"y\">\n<!-- made by a script -->\n<SVG viewBox='0 0 1 1'></SVG>";
        assert_eq!(media_type_of("a.svg", svg), "image/svg+xml");
        assert_eq!(media_type_of("a.svg", b"<svg>"), "image/svg+xml");
    }

    /// The extension and the bytes disagree, or the extension is not known: bytes to download, never
    /// a picture.
    #[test]
    fn a_disagreement_or_an_unknown_name_is_octet_stream() {
        for (name, bytes) in [
            // An image by name, not by its bytes.
            ("fake.png", b"<html>not a png</html>".as_slice()),
            ("fake.png", SVG),
            ("fake.svg", PNG),
            ("fake.svg", b"just some text"),
            ("fake.svg", b"<svgx>not an svg element"),
            ("fake.jpg", PNG),
            ("fake.gif", b""),
            // Not an image by name, an image by its bytes.
            ("hidden.txt", PNG),
            ("hidden.pdf", SVG),
            // Unknown extensions and no extension, and not an image.
            ("blob.bin", b"\0\x01\x02"),
            ("Makefile", b"all:\n"),
            ("archive.7z", b"7z"),
        ] {
            assert_eq!(
                media_type_of(name, bytes),
                "application/octet-stream",
                "{name}"
            );
        }
    }

    #[test]
    fn a_file_with_no_name_to_go_by_is_the_image_its_bytes_say() {
        assert_eq!(media_type_of("chart", PNG), "image/png");
        assert_eq!(media_type_of("chart.dat", SVG), "image/svg+xml");
    }

    #[test]
    fn the_description_names_the_cap() {
        assert_eq!(
            MAX_ARTIFACT_FILE_BYTES,
            4 * 1024 * 1024,
            "the tool says 4 MiB"
        );
        assert_eq!(
            adam_runtime::MAX_RUN_FILE_BYTES,
            6 * 1024 * 1024,
            "the tool says 6 MiB"
        );
    }

    fn worktree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("out")).unwrap();
        fs::write(dir.path().join("out/chart.svg"), SVG).unwrap();
        fs::write(dir.path().join(".git"), "gitdir: /elsewhere\n").unwrap();
        dir
    }

    #[test]
    fn a_file_is_read_whole_under_its_own_name() {
        let dir = worktree();
        let shared = share_in(dir.path(), "out/chart.svg", None).unwrap();
        assert_eq!(shared.filename, "chart.svg");
        assert_eq!(shared.name, "chart.svg");
        assert_eq!(shared.media_type, "image/svg+xml");
        assert_eq!(shared.bytes, SVG);

        let named = share_in(dir.path(), "./out/chart.svg", Some("  The chart\n")).unwrap();
        assert_eq!(named.name, "The chart");
        assert_eq!(named.filename, "chart.svg");
    }

    #[test]
    fn a_link_is_shared_under_its_own_name_and_a_link_out_is_refused() {
        let dir = worktree();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "s3cr3t").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            dir.path().join("leak.txt"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("outdir")).unwrap();
        std::os::unix::fs::symlink("out/chart.svg", dir.path().join("latest.svg")).unwrap();
        std::os::unix::fs::symlink(".git", dir.path().join("gitlink")).unwrap();

        let ok = share_in(dir.path(), "latest.svg", None).unwrap();
        assert_eq!(
            (ok.filename.as_str(), ok.bytes.as_slice()),
            ("latest.svg", SVG)
        );

        for (path, needle) in [
            ("leak.txt", "outside the worktree"),
            ("outdir/secret.txt", "outside the worktree"),
            ("gitlink", ".git"),
        ] {
            let refused = share_in(dir.path(), path, None).unwrap_err();
            assert!(refused.contains(needle), "{path}: {refused}");
            assert!(!refused.contains("s3cr3t"), "{path}: {refused}");
        }
    }

    #[test]
    fn paths_that_leave_the_worktree_or_enter_git_are_refused() {
        let dir = worktree();
        for (path, needle) in [
            ("../x.png", "`..`"),
            ("out/../../x.png", "`..`"),
            ("/etc/passwd", "absolute"),
            (".git", ".git"),
            (".git/config", ".git"),
            (".GIT/config", ".git"),
            ("out/.git/config", ".git"),
            ("", "path is required"),
            ("   ", "path is required"),
            ("nope.png", "does not exist"),
            ("out", "is a directory"),
            (".", "root of the worktree"),
        ] {
            let refused = share_in(dir.path(), path, None).unwrap_err();
            assert!(refused.contains(needle), "{path:?}: {refused}");
        }
    }

    #[test]
    fn a_file_over_the_cap_is_refused_and_one_at_the_cap_is_shared() {
        let dir = worktree();
        fs::write(
            dir.path().join("big.bin"),
            vec![1u8; MAX_ARTIFACT_FILE_BYTES + 1],
        )
        .unwrap();
        let refused = share_in(dir.path(), "big.bin", None).unwrap_err();
        assert!(
            refused.contains("over the limit of 4194304 bytes"),
            "{refused}"
        );
        assert!(refused.contains("4194305 bytes"), "{refused}");

        fs::write(
            dir.path().join("fits.bin"),
            vec![1u8; MAX_ARTIFACT_FILE_BYTES],
        )
        .unwrap();
        let shared = share_in(dir.path(), "fits.bin", None).unwrap();
        assert_eq!(shared.bytes.len(), MAX_ARTIFACT_FILE_BYTES);
        assert_eq!(shared.media_type, "application/octet-stream");
    }

    #[test]
    fn a_file_that_is_not_a_regular_file_is_refused() {
        let dir = worktree();
        // A fifo would block a read forever.
        let fifo = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if made.is_ok_and(|s| s.success()) {
            let refused = share_in(dir.path(), "pipe", None).unwrap_err();
            assert!(refused.contains("not a regular file"), "{refused}");
        }
    }

    mod swapped_tests {
        use adam_workspace::safe_fs::race;

        use super::*;
        use crate::tools::files::swapped::*;

        #[test]
        fn a_share_does_not_follow_a_slot_swapped_after_the_path_was_checked() {
            let p = pair();
            let (slot, other) = (p.slot.clone(), p.other.clone());
            let hook = race::on_checkpoint(&p.slot, move |at, _| {
                if at == "read" {
                    swap_slot(&slot, &other);
                }
            });
            let got = share_in(&p.slot, "top.txt", None);
            assert_eq!(hook.reached("read"), 1, "the swap was made");
            let shared = got.unwrap();
            assert_eq!(shared.bytes, MINE_TOP.as_bytes(), "the slot's own file");
        }

        #[test]
        fn a_share_does_not_follow_a_directory_swapped_after_the_path_was_checked() {
            let p = pair();
            let (slot, other) = (p.slot.clone(), p.other.clone());
            let hook = race::on_checkpoint(&p.slot, move |at, _| {
                if at == "read" {
                    swap_sub(&slot, &other);
                }
            });
            let got = share_in(&p.slot, "sub/file.txt", None);
            assert_eq!(hook.reached("read"), 1, "the swap was made");
            let leaked = match &got {
                Ok(shared) => String::from_utf8_lossy(&shared.bytes).contains(SECRET),
                Err(why) => why.contains(SECRET),
            };
            assert!(!leaked, "{got:?}");
        }
    }
}
