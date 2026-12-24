//! What git needs in a run pod (ADR 0041), with real git and real mounts, no cluster.
//!
//! A run pod mounts its own run's directory read-write, a worktree's mirror READ-ONLY and the worktree's own directory in
//! the mirror (`<mirror>/worktrees/<name>`) read-write on top, each at the path the coder has it at, and nothing else of
//! the volume. On top of the worktree's directory, READ-ONLY, are four entries the coder's git follows out of it or acts
//! on: HEAD, commondir and gitdir (single-file mounts) and logs (a directory). This builds that view in a private mount
//! namespace (bind mounts, as the container runtime makes them from the pod's subPath mounts) and runs git as uid 10001
//! in it:
//!
//! * what a repository's checks do with git works: status (also after the working tree changed: the index is refreshed in
//!   the worktree's own directory), log, diff, describe, rev-parse, grep;
//! * what writes an object, a ref or the configuration of the shared mirror fails: add, commit, stash, reset, tag, branch,
//!   config, and a write to the mirror's config, hooks, refs, objects or worktrees/; so does moving HEAD (switch, checkout
//!   of another commit), which appends to the reflog in logs/;
//! * nothing of another run, of meta/ or of another mirror is there, and a scratch project (its own repository inside the
//!   run's directory) commits;
//! * the four read-only entries cannot be written, appended to, renamed over, replaced by a link or removed (the coder's
//!   git would follow a rewritten commondir to another repository, appends to a reflog that is a link, and resets the
//!   branch a rewritten HEAD names, which could be another run's), the files owned by the very uid that tries, and git
//!   still works with them: nothing git does for what a check needs writes HEAD;
//! * every slot (the worktree and the scratch project) is a mount point of its own on top of the run's directory: the pod
//!   cannot rename it, move it, remove it or exchange it with a sibling, which is what lets the coder's git, which finds
//!   its work tree by name, rely on the name (EBUSY); a directory of the run that is not a slot still renames, is replaced
//!   and is exchanged (the control: the refusals are the mounts' doing), the slot keeps its inode, and git works in it.
//!
//! It needs root, unshare and setpriv: `cargo xtask cluster git-in-run-pod --sudo`. Without a mount namespace it says so
//! and passes, unless `ADAM_TEST_REQUIRE_MOUNTS=1` (CI sets it).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::util::{Captured, Cmd, Report, env_or, which};

/// Set in the private mount namespace.
const INNER: &str = "ADAM_GIT_POD_INNER";
const MIRROR: &str = "/work/git/example.test/o/r.git";
const WORKTREE: &str = "/work/workspaces/a/r";
const SLOTS: [&str; 2] = [WORKTREE, "/work/workspaces/a/scratch"];

/// What a line of the pod's shell must do.
enum Want {
    Works,
    Fails,
    /// What it prints holds this text.
    Says(&'static str),
    /// Its standard output is these words.
    Equals(&'static str),
}
use Want::{Equals, Fails, Says, Works};

/// What is expected, what it proves, and the line of shell. `Pod::fill` replaces the names in braces.
type Check = (Want, &'static str, &'static str);

/// What a run pod sees.
const SEES: &[Check] = &[
    (
        Equals("git workspaces"),
        "the volume's root has the mount points of git and workspaces, and nothing else",
        "ls /work",
    ),
    (
        Equals("a"),
        "no other run's directory",
        "ls /work/workspaces",
    ),
    (Fails, "no meta/", "test -e /work/meta"),
    (
        Fails,
        "another run's files cannot be read",
        "cat /work/workspaces/b/r/private.txt",
    ),
    (
        Fails,
        "another mirror is not there",
        "test -e /work/git/example.test/p",
    ),
];

/// What git does in the run's worktree.
const GIT: &[Check] = &[
    (
        Says("agent/a"),
        "status names the branch",
        "cd {w} && git status --short --branch",
    ),
    (Works, "log", "cd {w} && git log --oneline | grep -q seed"),
    (
        Works,
        "describe finds the tag the mirror has",
        "cd {w} && git describe --tags | grep -q v1.0",
    ),
    (Works, "rev-parse", "cd {w} && git rev-parse HEAD"),
    (
        Works,
        "diff, ls-files and grep",
        "cd {w} && git diff --stat && git ls-files | grep -q README && git grep -q hi",
    ),
    (Works, "worktree list", "cd {w} && git worktree list"),
    (
        Works,
        "blame, show, for-each-ref and the branch's name",
        r#"cd {w} && git blame README.md >/dev/null && git show -s HEAD >/dev/null && git for-each-ref >/dev/null && test "$(git branch --show-current)" = agent/a"#,
    ),
    (
        Works,
        "show a remote-tracking-free ref of the mirror",
        "cd {w} && git show --stat main",
    ),
];

/// What git does there after a file changed.
const GIT_AFTER_A_CHANGE: &[Check] = &[
    (
        Says("M README.md"),
        "status sees a change and an untracked file",
        "cd {w} && git status --short",
    ),
    (
        Works,
        "the index is refreshed in the worktree's own directory",
        "cd {w} && touch README.md && git status --short && test -f {admin}/index",
    ),
    (
        Works,
        "a file is put back from the index",
        "cd {w} && git checkout -- README.md && ! git status --short | grep -q README",
    ),
    (
        Fails,
        "HEAD cannot be moved by git: its reflog (logs/HEAD) is read-only, and git appends to it",
        "cd {w} && git switch --detach main",
    ),
    (
        Says("Read-only file system"),
        "and git says why",
        "cd {w} && git switch --detach main",
    ),
    (
        Works,
        "writes to the worktree and the run's directory",
        "echo y > {w}/y.txt && echo y > /work/workspaces/a/y.txt && touch {admin}/probe",
    ),
    (
        Works,
        "a scratch project is a repository of its own and commits",
        "cd /work/workspaces/a/scratch && git add -A && git commit -qm s",
    ),
];

/// What the pod cannot change in the worktree's directory.
const ENTRIES: &[Check] = &[
    (
        Fails,
        "HEAD cannot be written (it would name another run's branch, which the coder would then reset)",
        "echo 'ref: refs/heads/agent/b' > {admin}/HEAD",
    ),
    (
        Fails,
        "HEAD cannot be appended to",
        "echo x >> {admin}/HEAD",
    ),
    (
        Fails,
        "HEAD cannot be renamed over",
        "echo 'ref: refs/heads/agent/b' > {admin}/h2 && mv {admin}/h2 {admin}/HEAD",
    ),
    (Fails, "HEAD cannot be removed", "rm {admin}/HEAD"),
    (
        Fails,
        "HEAD cannot be replaced by a link",
        "ln -sf /etc/passwd {admin}/HEAD",
    ),
    (
        Fails,
        "git cannot point HEAD at another branch",
        "cd {w} && git symbolic-ref HEAD refs/heads/agent/b",
    ),
    (
        Fails,
        "git cannot detach HEAD (update-ref --no-deref)",
        "cd {w} && git update-ref --no-deref HEAD main",
    ),
    (
        Equals("ref: refs/heads/agent/a"),
        "HEAD says what git wrote",
        "cat {admin}/HEAD",
    ),
    (
        Fails,
        "commondir cannot be written",
        "echo /elsewhere > {admin}/commondir",
    ),
    (
        Fails,
        "commondir cannot be appended to",
        "echo x >> {admin}/commondir",
    ),
    (
        Fails,
        "commondir cannot be renamed over",
        "echo /elsewhere > {admin}/c2 && mv {admin}/c2 {admin}/commondir",
    ),
    (Fails, "commondir cannot be removed", "rm {admin}/commondir"),
    (
        Fails,
        "commondir cannot be replaced by a link",
        "ln -sf /etc/passwd {admin}/commondir",
    ),
    (
        Fails,
        "gitdir cannot be written",
        "echo /work/workspaces/b/r/.git > {admin}/gitdir",
    ),
    (
        Fails,
        "gitdir cannot be renamed over",
        "echo x > {admin}/g2 && mv {admin}/g2 {admin}/gitdir",
    ),
    (Fails, "gitdir cannot be removed", "rm {admin}/gitdir"),
    (
        Fails,
        "logs cannot be moved away",
        "mv {admin}/logs {admin}/logs.moved",
    ),
    (Fails, "logs cannot be removed", "rm -r {admin}/logs"),
    (
        Fails,
        "a link cannot be put at logs/HEAD",
        "rm {admin}/logs/HEAD && ln -s /etc/passwd {admin}/logs/HEAD",
    ),
    (
        Fails,
        "logs/HEAD cannot be replaced",
        "echo x > {admin}/logs/new && mv {admin}/logs/new {admin}/logs/HEAD",
    ),
    (
        Fails,
        "nothing can be made in logs",
        "touch {admin}/logs/new",
    ),
    (
        Equals("../.."),
        "commondir says what git wrote",
        "cat {admin}/commondir",
    ),
];

/// What still works with the read-only entries in place.
const ENTRIES_LEFT_ALONE: &[Check] = &[
    (
        Works,
        "git still works with them in place",
        "cd {w} && git status --short && git log --oneline | grep -q seed && git diff --stat",
    ),
    (
        Works,
        "the other entries of the directory are writable (the index, a lock, a probe)",
        "touch {admin}/probe2 && cd {w} && touch README.md && git status --short && test -f {admin}/index",
    ),
];

/// What the pod cannot do to a slot's directory.
const SLOT: &[Check] = &[
    (
        Fails,
        "the slot {name} cannot be renamed",
        "mv {slot} {slot}.moved",
    ),
    (
        Says("busy"),
        "and the reason is that it is a mount point ({name})",
        "mv {slot} {slot}.moved",
    ),
    (
        Fails,
        "the slot {name} cannot be moved to another name of the run's directory",
        "mv {slot} /work/workspaces/a/elsewhere",
    ),
    (Fails, "the slot {name} cannot be removed", "rmdir {slot}"),
    (
        Says("busy"),
        "and the reason is that it is a mount point (rmdir of {name})",
        "rmdir {slot}",
    ),
    (
        Fails,
        "the slot {name} cannot be replaced by a link to another run's slot",
        "mv {slot} {slot}.moved && ln -s /work/workspaces/b/r {slot}",
    ),
];

/// The same, with an exchange of two directories.
const SLOT_EXCHANGE: &[Check] = &[
    (
        Fails,
        "the slot {name} cannot be exchanged with a sibling",
        "python3 {exchange} {slot} /work/workspaces/a/sibling",
    ),
    (
        Says("busy"),
        "and the reason is that it is a mount point (exchange of {name})",
        "python3 {exchange} {slot} /work/workspaces/a/sibling",
    ),
];

/// The slots after those attempts, and the control: what is not a slot is the pod's to rename, replace and exchange.
const AFTER_THE_SLOTS: &[Check] = &[
    (
        Fails,
        "the run's own directory cannot be renamed either",
        "mv /work/workspaces/a /work/workspaces/a2",
    ),
    (
        Works,
        "the slots are what they were: a worktree's .git file, a scratch project's .git directory",
        "test -f /work/workspaces/a/r/.git && test -d /work/workspaces/a/scratch/.git",
    ),
    (
        Works,
        "a directory of the run that is not a slot renames",
        "mv /work/workspaces/a/sibling /work/workspaces/a/sibling.moved && mv /work/workspaces/a/sibling.moved /work/workspaces/a/sibling",
    ),
    (
        Works,
        "and can be replaced by a link",
        "mv /work/workspaces/a/sibling /work/workspaces/a/sibling.moved && ln -s /work/workspaces/b /work/workspaces/a/sibling && rm /work/workspaces/a/sibling && mv /work/workspaces/a/sibling.moved /work/workspaces/a/sibling",
    ),
    (
        Works,
        "git works in the slots that are mounts",
        "cd {w} && git status --short --branch | grep -q agent/a && cd /work/workspaces/a/scratch && git status --short",
    ),
    (
        Works,
        "and the slot is written in, as before",
        "echo z > {w}/z.txt && echo z > /work/workspaces/a/scratch/z.txt && rm {w}/z.txt /work/workspaces/a/scratch/z.txt",
    ),
];

/// The control of the exchange.
const CONTROL_EXCHANGE: &[Check] = &[(
    Works,
    "and exchanged with another",
    "python3 {exchange} /work/workspaces/a/sibling /work/workspaces/a/sibling2 && python3 {exchange} /work/workspaces/a/sibling /work/workspaces/a/sibling2",
)];

/// What is refused.
const REFUSED: &[Check] = &[
    (Fails, "add", "cd {w} && echo z > z.txt && git add z.txt"),
    (Fails, "commit", "cd {w} && git commit -qam x"),
    (Fails, "stash", "cd {w} && echo z >> README.md && git stash"),
    (Fails, "reset --hard", "cd {w} && git reset -q --hard"),
    (Fails, "tag", "cd {w} && git tag evil"),
    (Fails, "branch", "cd {w} && git branch evil"),
    (Fails, "config", "cd {w} && git config --local user.name x"),
    (
        Fails,
        "a write to the mirror's config",
        "echo x >> {mirror}/config",
    ),
    (
        Fails,
        "a write to the mirror's hooks",
        "echo x > {mirror}/hooks/post-checkout",
    ),
    (
        Fails,
        "a new ref in the mirror",
        "mkdir {mirror}/refs/heads/evil",
    ),
    (
        Fails,
        "a new object in the mirror",
        "mkdir {mirror}/objects/ff",
    ),
    (
        Fails,
        "a new worktree directory in the mirror",
        "mkdir {mirror}/worktrees/new",
    ),
    (
        Fails,
        "a change to the mirror's HEAD",
        "echo ref: refs/heads/evil > {mirror}/HEAD",
    ),
];

/// The volume, as the coder leaves it.
const SEED: &str = r#"
set -eu
mirror=/work/git/example.test/o/r.git
mkdir -p /work/git/example.test/o /work/git/example.test/p /work/workspaces/a /work/workspaces/b /work/meta/b
mkdir /work/workspaces/a/sibling /work/workspaces/a/sibling2
git init -q --bare -b main "$mirror"
git init -q --bare -b main /work/git/example.test/p/other.git
seed=$(mktemp -d)
git init -q -b main "$seed"
cd "$seed"
echo hi > README.md
git add README.md
git commit -qm seed
git tag -a v1.0 -m release
git push -q "$mirror" main v1.0
cd "$mirror"
git branch --no-track agent/a main
git branch --no-track agent/b main
git worktree add -q /work/workspaces/a/r agent/a
git worktree add -q /work/workspaces/b/r agent/b
echo private > /work/workspaces/b/r/private.txt
echo "{}" > /work/meta/b/r.json
git init -q /work/workspaces/a/scratch
echo s > /work/workspaces/a/scratch/s.txt
rm -rf "$seed"
"#;

/// renameat2(RENAME_EXCHANGE) of two paths, by hand: coreutils' mv has no --exchange on the runner. Prints the error.
const EXCHANGE: &str = r#"
import ctypes, os, sys
libc = ctypes.CDLL(None, use_errno=True)
AT_FDCWD, RENAME_EXCHANGE = -100, 2
if libc.renameat2(AT_FDCWD, os.fsencode(sys.argv[1]), AT_FDCWD, os.fsencode(sys.argv[2]), RENAME_EXCHANGE) != 0:
    err = ctypes.get_errno()
    print(os.strerror(err))
    sys.exit(err)
"#;

/// The shell of the pod: uid 10001, its own git identity, and nothing of the machine's git configuration.
struct Pod {
    /// The worktree's directory in the mirror.
    admin: String,
    /// The script that exchanges two directories.
    exchange: PathBuf,
}

fn as_pod(script: &str) -> Result<Captured> {
    Cmd::new("setpriv")
        .args(["--reuid=10001", "--regid=10001", "--clear-groups", "env"])
        .args(["HOME=/tmp", "GIT_CONFIG_GLOBAL=/dev/null"])
        .args(["GIT_CONFIG_NOSYSTEM=1", "GIT_AUTHOR_NAME=a"])
        .args(["GIT_AUTHOR_EMAIL=a@example.test", "GIT_COMMITTER_NAME=a"])
        .args(["GIT_COMMITTER_EMAIL=a@example.test", "sh", "-c", script])
        .capture()
}

/// `as_pod`, and it must succeed.
fn as_pod_must(script: &str) -> Result<String> {
    let out = as_pod(script)?;
    if !out.success() {
        bail!("the pod's shell failed: {}", out.combined().trim());
    }
    Ok(out.stdout)
}

fn meets(want: &Want, out: &Captured) -> bool {
    match want {
        Works => out.success(),
        Fails => !out.success(),
        Says(text) => out.combined().contains(text),
        Equals(words) => out.stdout.split_whitespace().eq(words.split_whitespace()),
    }
}

impl Pod {
    fn fill(&self, text: &str, slot: &str) -> String {
        let name = slot.rsplit('/').next().unwrap_or(slot);
        text.replace("{w}", WORKTREE)
            .replace("{admin}", &self.admin)
            .replace("{mirror}", MIRROR)
            .replace("{exchange}", &self.exchange.to_string_lossy())
            .replace("{slot}", slot)
            .replace("{name}", name)
    }

    fn check(&self, report: &mut Report, checks: &[Check]) -> Result<()> {
        self.check_slot(report, checks, "")
    }

    fn check_slot(&self, report: &mut Report, checks: &[Check], slot: &str) -> Result<()> {
        for (want, what, script) in checks {
            let out = as_pod(&self.fill(script, slot))?;
            let what = self.fill(what, slot);
            report.check(meets(want, &out), &what, &what);
        }
        Ok(())
    }
}

fn mount(args: &[&str]) -> Result<()> {
    let out = Cmd::new("mount").args(args).capture()?;
    if !out.success() {
        bail!("mount {}: {}", args.join(" "), out.stderr.trim());
    }
    Ok(())
}

fn bind(from: &Path, to: &str) -> Result<()> {
    mount(&["--bind", &from.to_string_lossy(), to])
}

fn read_only(at: &str) -> Result<()> {
    mount(&["-o", "remount,bind,ro", at])
}

/// /work in the private mount namespace, unmounted and removed when this is dropped.
struct Work {
    made: bool,
}

impl Work {
    fn new() -> Result<Self> {
        let made = !Path::new("/work").exists();
        std::fs::create_dir_all("/work").context("make /work")?;
        Ok(Self { made })
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = Cmd::new("umount").args(["-R", "/work"]).capture();
        if self.made {
            let _ = std::fs::remove_dir("/work");
        }
    }
}

/// Whether this runs as root and can make a private mount namespace.
fn can_mount() -> bool {
    let root = Cmd::new("id")
        .arg("-u")
        .capture()
        .is_ok_and(|out| out.stdout.trim() == "0");
    root && which("setpriv")
        && Cmd::new("unshare")
            .args(["-m", "--propagation", "private", "true"])
            .capture()
            .is_ok_and(|out| out.success())
}

pub fn run(sudo: bool) -> Result<()> {
    let required = env_or("ADAM_TEST_REQUIRE_MOUNTS", "") == "1";
    if std::env::var_os(INNER).is_some() {
        return check(required);
    }
    let myself = std::env::current_exe().context("find xtask itself")?;
    let job = ["cluster", "git-in-run-pod"];
    let ended = if sudo {
        let keep = format!("ADAM_TEST_REQUIRE_MOUNTS={}", u8::from(required));
        Cmd::new("sudo")
            .args(["env", &keep])
            .arg(myself)
            .args(job)
            .exit_code()?
    } else if can_mount() {
        Cmd::new("unshare")
            .args(["-m", "--propagation", "private"])
            .arg(myself)
            .args(job)
            .env(INNER, "1")
            .exit_code()?
    } else if required {
        bail!(
            "no mount namespace (needs root, unshare and setpriv), and ADAM_TEST_REQUIRE_MOUNTS=1"
        );
    } else {
        println!("skipped: needs root, unshare and setpriv (run it with --sudo)");
        0
    };
    if ended != 0 {
        bail!("git in a run pod FAILED (above)");
    }
    Ok(())
}

/// The volume and the script of the exchange, removed at the end.
fn scratch() -> Result<(crate::util::TempDir, PathBuf, PathBuf)> {
    let dir = crate::util::TempDir::new("git-in-run-pod")?;
    let (volume, exchange) = (dir.path().join("volume"), dir.path().join("exchange.py"));
    std::fs::create_dir(&volume)?;
    std::fs::write(&exchange, EXCHANGE)?;
    for (path, mode) in [(dir.path(), 0o755), (&volume, 0o755), (&exchange, 0o644)] {
        crate::util::set_mode(path, mode)?;
    }
    let out = Cmd::new("chown")
        .arg("10001:10001")
        .arg(&volume)
        .capture()?;
    if !out.success() {
        bail!("give the volume to the pod's user: {}", out.stderr.trim());
    }
    Ok((dir, volume, exchange))
}

fn check(required: bool) -> Result<()> {
    let mut report = Report::default();
    let (_dir, volume, exchange) = scratch()?;
    let _work = Work::new()?;

    // The volume, as the coder leaves it, seen from the coder at /work.
    bind(&volume, "/work")?;
    as_pod_must(SEED)?;
    // git names the directory of a worktree in the mirror as it likes (r, r1, ...): read it from the .git file.
    let link = std::fs::read_to_string(format!("{WORKTREE}/.git"))?;
    let admin = link.trim().trim_start_matches("gitdir: ").to_string();
    let Some(entry) = admin.strip_prefix(&format!("{MIRROR}/worktrees/")) else {
        bail!("the worktree's directory in the mirror is {admin}");
    };
    let on_volume = volume
        .join("git/example.test/o/r.git/worktrees")
        .join(entry);
    let pod = Pod {
        admin: admin.clone(),
        exchange,
    };

    // The run pod's view of run a: a tmpfs for the image's /work and the mounts, parents first.
    let out = Cmd::new("umount").arg("/work").capture()?;
    if !out.success() {
        bail!("umount /work: {}", out.stderr.trim());
    }
    mount(&["-t", "tmpfs", "tmpfs", "/work"])?;
    std::fs::create_dir_all("/work/workspaces/a")?;
    std::fs::create_dir_all(MIRROR)?;
    bind(&volume.join("workspaces/a"), "/work/workspaces/a")?;
    // What the slot mounts below close: with only the run's directory mounted, the pod renames a slot and puts what it
    // likes at its name. `mv` and back leaves the volume as it was.
    pod.check(&mut report, &[(
        Works,
        "without a mount of its own a slot can be renamed and replaced by a link (what the slot mounts close)",
        "mv /work/workspaces/a/scratch /work/workspaces/a/scratch.moved && ln -s /work/workspaces/b/r /work/workspaces/a/scratch && rm /work/workspaces/a/scratch && mv /work/workspaces/a/scratch.moved /work/workspaces/a/scratch",
    )])?;
    // Each slot is a mount of its own on top of the run's directory (the pod's subPath mounts): a mount point cannot be
    // renamed, moved, removed or replaced from inside the pod.
    for slot in SLOTS {
        bind(&volume.join(slot.trim_start_matches("/work/")), slot)?;
    }
    bind(&volume.join("git/example.test/o/r.git"), MIRROR)?;
    read_only(MIRROR)?;
    bind(&on_volume, &admin)?;
    for name in ["HEAD", "commondir", "gitdir", "logs"] {
        let at = format!("{admin}/{name}");
        bind(&on_volume.join(name), &at)?;
        read_only(&at)?;
    }

    println!("-- what a run pod sees");
    pod.check(&mut report, SEES)?;
    println!("-- what git does in the run's worktree");
    pod.check(&mut report, GIT)?;
    as_pod_must(&format!(
        "cd {WORKTREE} && echo more >> README.md && touch new.txt"
    ))?;
    pod.check(&mut report, GIT_AFTER_A_CHANGE)?;

    println!("-- what the pod cannot change in the worktree's directory");
    pod.check(&mut report, ENTRIES)?;
    let says = |name: &str, want: &str| {
        std::fs::read_to_string(on_volume.join(name)).is_ok_and(|text| text.trim() == want)
    };
    report.check(
        says("HEAD", "ref: refs/heads/agent/a")
            && says("commondir", "../..")
            && std::fs::symlink_metadata(on_volume.join("logs/HEAD")).is_ok_and(|m| m.is_file()),
        "the coder's side of the volume is as git wrote it",
        "the coder's side of the volume changed",
    );
    pod.check(&mut report, ENTRIES_LEFT_ALONE)?;

    println!("-- what the pod cannot do to a slot's directory");
    let can_exchange = which("python3");
    if !can_exchange && required {
        report.bad(
            "python3 is needed for the exchange of two directories, and ADAM_TEST_REQUIRE_MOUNTS=1",
        );
    } else if !can_exchange {
        println!("skipped the exchange of two directories: no python3");
    }
    let inodes = || as_pod(&format!("stat -c '%i' {}", SLOTS.join(" "))).map(|out| out.stdout);
    let before = inodes()?;
    for slot in SLOTS {
        pod.check_slot(&mut report, SLOT, slot)?;
        if can_exchange {
            pod.check_slot(&mut report, SLOT_EXCHANGE, slot)?;
        }
    }
    report.check(
        inodes()? == before,
        "the slots are the very directories they were",
        "a slot is another directory than it was",
    );
    pod.check(&mut report, AFTER_THE_SLOTS)?;
    if can_exchange {
        pod.check(&mut report, CONTROL_EXCHANGE)?;
    }

    println!("-- what is refused");
    pod.check(&mut report, REFUSED)?;
    report.verdict("git in a run pod")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_fails_when_the_pod_does_the_opposite() {
        let out = |code, stdout: &str, stderr: &str| Captured {
            code: Some(code),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        assert!(meets(&Works, &out(0, "", "")) && !meets(&Works, &out(1, "", "")));
        assert!(meets(&Fails, &out(1, "", "")) && !meets(&Fails, &out(0, "", "")));
        assert!(meets(&Says("busy"), &out(1, "", "Device busy")));
        assert!(!meets(&Says("busy"), &out(1, "", "denied")));
        assert!(meets(&Equals("a b"), &out(0, "a\nb\n", "")));
        assert!(!meets(&Equals("a"), &out(0, "a\nb\n", "")));
    }

    #[test]
    fn every_name_in_braces_is_filled() {
        let pod = Pod {
            admin: "/admin".into(),
            exchange: "/x.py".into(),
        };
        let left = regex::Regex::new(r"\{[a-z]+\}").unwrap();
        for table in [
            SEES,
            GIT,
            GIT_AFTER_A_CHANGE,
            ENTRIES,
            ENTRIES_LEFT_ALONE,
            SLOT,
            SLOT_EXCHANGE,
            AFTER_THE_SLOTS,
            CONTROL_EXCHANGE,
            REFUSED,
        ] {
            assert!(!table.is_empty());
            for (_, what, script) in table {
                for text in [what, script] {
                    let filled = pod.fill(text, "/work/s");
                    assert!(!left.is_match(&filled), "{filled}");
                }
            }
        }
    }
}
