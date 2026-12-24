//! An agent folder of the dev stack: the persona it gives, and a service restarted on an edited copy of it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::afterwards::{Afterwards, Step, up};
use crate::util::{Cmd, Report, TempDir, env_or, root};

/// Who the folder says the agent is. The scripted models greet from these two.
#[derive(Clone, Debug, PartialEq)]
pub struct Persona {
    /// `display_name: <name>` under `vars`.
    pub name: String,
    /// The line `In one sentence: <summary>.` that opens the body.
    pub summary: String,
}

const NAME: &str = "display_name:";
const SUMMARY: &str = "In one sentence: ";

impl Persona {
    pub fn read(instructions: &str) -> Result<Self> {
        let find = |f: fn(&str) -> Option<&str>| instructions.lines().find_map(f);
        let name = find(|l| l.trim_start().strip_prefix(NAME));
        let summary = find(|l| l.strip_prefix(SUMMARY)?.trim_end().strip_suffix('.'));
        match (name.map(str::trim), summary) {
            (Some(name), Some(summary)) if !name.is_empty() && !summary.is_empty() => Ok(Self {
                name: name.into(),
                summary: summary.into(),
            }),
            _ => bail!("no 'display_name:' var or no 'In one sentence: <summary>.' line"),
        }
    }

    /// The instructions with another persona: its variable, the card's name when it is the same, and the summary.
    pub fn replace(&self, instructions: &str, by: &Persona) -> String {
        let edit = |line: &str| {
            let indent = &line[..line.len() - line.trim_start().len()];
            let rest = line.trim();
            if rest.starts_with(NAME) {
                format!("{indent}{NAME} {}\n", by.name)
            } else if rest.strip_prefix("name:").map(str::trim) == Some(&self.name) {
                format!("{indent}name: {}\n", by.name)
            } else if line.starts_with(SUMMARY) {
                format!("{SUMMARY}{}.\n", by.summary)
            } else {
                format!("{line}\n")
            }
        };
        instructions.lines().map(edit).collect()
    }
}

/// A folder named by a variable, or its default, from the repository's root.
pub struct Folder(PathBuf);

impl Folder {
    pub fn named(var: &str, default: &str) -> Result<Self> {
        let dir = root().join(env_or(var, default));
        let folder = Self(dir);
        folder.instructions()?;
        Ok(folder)
    }

    pub fn instructions(&self) -> Result<String> {
        let path = self.0.join("instructions.md");
        std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
    }

    pub fn persona(&self) -> Result<Persona> {
        Persona::read(&self.instructions()?).with_context(|| format!("in {}", self.0.display()))
    }

    /// A copy the container's user (10001) can read, after `edit`.
    pub fn copy(&self, edit: impl FnOnce(&Path) -> Result<()>) -> Result<TempDir> {
        let copy = TempDir::new("agent-folder")?;
        let all = self.0.join(".");
        run("cp", |cmd| cmd.arg("-R").arg(all).arg(copy.path()))?;
        edit(copy.path())?;
        run("chmod", |cmd| cmd.args(["-R", "a+rX"]).arg(copy.path()))?;
        Ok(copy)
    }
}

fn run(prog: &str, args: impl FnOnce(Cmd) -> Cmd) -> Result<()> {
    let out = args(Cmd::new(prog)).capture()?;
    if !out.success() {
        bail!("{prog}: {}", out.stderr.trim());
    }
    Ok(())
}

/// Whether step 3 of a scenario, which restarts a service, can run. `NO_RESTART=1` leaves it out; without it, a machine
/// that has no docker compose is an error.
pub fn may_restart() -> Result<bool> {
    if env_or("NO_RESTART", "") == "1" {
        return Ok(false);
    }
    let compose = Cmd::new("docker").args(["compose", "version"]).capture();
    if !compose.is_ok_and(|out| out.success()) {
        bail!("docker compose is not available here (NO_RESTART=1 leaves out what needs it)");
    }
    Ok(true)
}

/// A service that runs on other settings than the caller's. It is put back when this is dropped, or the job is killed.
pub struct Restarted {
    service: &'static str,
    after: Afterwards,
    _copy: TempDir,
}

impl Restarted {
    /// Restarts `service` with `folder_var` naming the copy, and these variables: the same image, no rebuild.
    pub fn on(
        service: &'static str,
        folder_var: &str,
        copy: TempDir,
        vars: &[(&str, &str)],
    ) -> Result<Self> {
        let mut after = Afterwards::new()?;
        after.then(&Step::Remove(copy.path().into()))?;
        after.then(&Step::Up(service.into()))?;
        let dir = copy.path().display().to_string();
        let restarted = Self {
            service,
            after,
            _copy: copy,
        };
        up(service, &[&[(folder_var, dir.as_str())], vars].concat())?;
        Ok(restarted)
    }

    /// Puts the service back on the caller's settings, with a line that says so.
    pub fn put_back(mut self, report: &mut Report) -> Result<()> {
        up(self.service, &[])?;
        report.ok(format!("{} restarted on the default folder", self.service));
        self.after.forget()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\ncard:\n  name: Ada\nvars:\n  display_name: Ada\nname: assistant\n---\nYour name is {{x}}.\nIn one sentence: I chat.\nMore.\n";

    fn persona(name: &str, summary: &str) -> Persona {
        Persona {
            name: name.into(),
            summary: summary.into(),
        }
    }

    #[test]
    fn a_persona_is_read_and_replaced() {
        let ada = Persona::read(TEXT).unwrap();
        assert_eq!(ada, persona("Ada", "I chat"));
        let cody = persona("Cody", "I only fix typos");
        let edited = ada.replace(TEXT, &cody);
        assert_eq!(Persona::read(&edited).unwrap(), cody);
        assert!(edited.contains("  name: Cody\n") && edited.contains("\nname: assistant\n"));
        assert!(edited.ends_with("I only fix typos.\nMore.\n"));
    }

    #[test]
    fn a_folder_without_a_persona_is_an_error() {
        assert!(Persona::read("In one sentence: I chat.\n").is_err());
        assert!(Persona::read("display_name: Ada\nIn one sentence: I chat\n").is_err());
    }

    #[test]
    fn the_folders_of_the_stack_have_a_persona() {
        for dir in ["dev/agents/assistant/agent", "crates/adam-coder/agent"] {
            Folder::named("XTASK_NO_SUCH_VARIABLE", dir)
                .unwrap()
                .persona()
                .unwrap();
        }
    }

    #[test]
    fn a_copy_is_edited_and_readable() {
        let folder = Folder(root().join("dev/agents/assistant/agent"));
        let copy = folder
            .copy(|dir| std::fs::write(dir.join("instructions.md"), "x").context("write"))
            .unwrap();
        let text = std::fs::read_to_string(copy.path().join("instructions.md")).unwrap();
        assert_eq!(text, "x");
    }
}
