//! The app's own `git` on the person's folder runs in the sandbox the host attached (ADR 0116,
//! decision 4): the same answers as outside it, the network off whatever the person's switch says,
//! and never a bare run when the sandbox cannot hold it.
//!
//! Like `sandbox.rs`: with `ADAM_TEST_REQUIRE_SANDBOX` set, a machine that cannot make the sandbox
//! **fails** these tests; without it they say so and stop. Nothing here tries to get out of the sandbox.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use adam_code_tools::governor::Governor;
use adam_code_tools::{PersonDir, find};
use adam_confine::sandbox::Guard;
use adam_confine::{Network, NetworkSwitch, Sandbox, SandboxPolicy};
use adam_llm_agent::ToolCtx;
use adam_runtime::CollectingSink;
use adam_workspace::{Confine, HostConfine, LocalGit, ProcessLimits};
use tokio::process::Command;

const HELPER: &str = env!("CARGO_BIN_EXE_adam-sandbox-exec");

fn required() -> bool {
    std::env::var("ADAM_TEST_REQUIRE_SANDBOX").is_ok_and(|v| !v.is_empty())
}

fn skipped(why: &str) {
    println!("::warning title=host git test skipped::{why}");
    eprintln!("SKIPPED: {why}");
}

/// A temporary base with the sandbox's temporary root and a home folder.
struct Fx {
    base: tempfile::TempDir,
    net: NetworkSwitch,
}

impl Fx {
    fn new() -> Self {
        let base = tempfile::Builder::new()
            .prefix("adam-hostgit")
            .tempdir()
            .unwrap();
        for d in ["home", "troot"] {
            std::fs::create_dir_all(base.path().join(d)).unwrap();
        }
        Self {
            base,
            net: NetworkSwitch::new(Network::Off),
        }
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.base.path().join(rel)
    }

    /// The full sandbox over `work`, or `None` (a loud note, or a failure when it is required).
    fn sandbox(&self, work: &Path) -> Option<Arc<Sandbox>> {
        self.sandbox_where(work, false)
    }

    /// The sandbox over `work`: full, or (`or_partial`, for a test whose network switch is on) partial.
    fn sandbox_where(&self, work: &Path, or_partial: bool) -> Option<Arc<Sandbox>> {
        let policy = SandboxPolicy::new(work, self.p("troot"))
            .with_home(self.p("home"))
            .with_helper(HELPER)
            .with_network(self.net.clone());
        let sb = adam_confine::sandbox_best_effort(policy);
        let got = sb.isolation();
        if got.is_full() || (or_partial && matches!(got, adam_workspace::Isolation::Partial(_))) {
            return Some(sb);
        }
        assert!(
            !required(),
            "ADAM_TEST_REQUIRE_SANDBOX is set but the sandbox is not available here: {got}"
        );
        skipped(&format!("the sandbox is not available here: {got}"));
        None
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository with a tracked file, a file in a folder and an ignored one.
fn repo(at: &Path) {
    std::fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(at.join("src")).unwrap();
    std::fs::write(at.join("src/lib.rs"), "fn a() {}\n").unwrap();
    std::fs::write(at.join(".gitignore"), "ignored.txt\n").unwrap();
    git(at, &["add", "."]);
    git(at, &["commit", "-q", "-m", "first"]);
    std::fs::write(at.join("ignored.txt"), "x").unwrap();
    std::fs::write(at.join("new.txt"), "n").unwrap();
}

/// What a set of questions to git answers, as bytes, in the directory.
async fn answers(work: &Path, host: Option<&HostConfine>) -> Vec<(String, bool, Vec<u8>)> {
    let questions: [&[&str]; 5] = [
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        &["rev-parse", "--show-toplevel"],
        &["rev-parse", "--git-dir"],
        &["rev-parse", "HEAD"],
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    ];
    let mut all = Vec::new();
    for args in questions {
        let mut cmd = LocalGit::new(work, None);
        if let Some(host) = host {
            cmd = cmd.confined(host);
        }
        let out = cmd.args(args).output().await.unwrap();
        all.push((args.join(" "), out.success, out.stdout));
    }
    all
}

fn host(sb: &Arc<Sandbox>) -> HostConfine {
    HostConfine::new(sb.clone(), ProcessLimits::new())
}

#[tokio::test]
async fn git_in_the_sandbox_answers_as_git_outside_it_in_a_plain_repository() {
    let fx = Fx::new();
    let work = fx.p("work");
    repo(&work);
    let Some(sb) = fx.sandbox(&work) else { return };
    let outside = answers(&work, None).await;
    assert!(outside.iter().all(|(_, ok, _)| *ok), "{outside:?}");
    assert!(
        String::from_utf8_lossy(&outside[0].2).contains("src/lib.rs"),
        "the control lists the files"
    );
    let inside = answers(&work, Some(&host(&sb))).await;
    assert_eq!(inside, outside, "the same answers inside as outside");
}

#[tokio::test]
async fn git_in_the_sandbox_answers_as_git_outside_it_in_a_linked_worktree() {
    let fx = Fx::new();
    let main = fx.p("main");
    repo(&main);
    let work = fx.p("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            work.to_str().unwrap(),
        ],
    );
    std::fs::write(work.join("only-here.txt"), "h").unwrap();
    let Some(sb) = fx.sandbox(&work) else { return };
    let outside = answers(&work, None).await;
    assert!(outside.iter().all(|(_, ok, _)| *ok), "{outside:?}");
    assert!(
        String::from_utf8_lossy(&outside[0].2).contains("only-here.txt"),
        "the control lists the worktree's own file"
    );
    let inside = answers(&work, Some(&host(&sb))).await;
    assert_eq!(inside, outside, "the same answers inside as outside");
}

/// The patch tool's git: the patch arrives on standard input and the folder's files change, while the
/// folder's own `.git` stays untouched (it is read-only in there).
#[tokio::test]
async fn a_patch_applied_by_the_hosts_git_in_the_sandbox_changes_the_folder_and_not_its_git() {
    let fx = Fx::new();
    let work = fx.p("work");
    repo(&work);
    let Some(sb) = fx.sandbox(&work) else { return };
    // The patch: what `git diff` says of an edit, then the edit is undone.
    std::fs::write(work.join("src/lib.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    let diff = std::process::Command::new("git")
        .args(["diff", "--", "src/lib.rs"])
        .current_dir(&work)
        .output()
        .unwrap()
        .stdout;
    assert!(!diff.is_empty(), "the control: there is a patch");
    git(&work, &["checkout", "--", "src/lib.rs"]);
    assert_eq!(
        std::fs::read_to_string(work.join("src/lib.rs")).unwrap(),
        "fn a() {}\n"
    );
    let index_before = std::fs::read(work.join(".git/index")).unwrap();
    let out = LocalGit::new(&work, None)
        .confined(&host(&sb))
        .args(["apply", "-"])
        .stdin(diff)
        .output()
        .await
        .unwrap();
    assert!(out.success, "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        std::fs::read_to_string(work.join("src/lib.rs")).unwrap(),
        "fn a() {}\nfn b() {}\n",
        "the patch edited the folder's file"
    );
    assert_eq!(
        std::fs::read(work.join(".git/index")).unwrap(),
        index_before,
        "and nothing of the folder's git"
    );
}

/// A command that connects to a TCP listener of this process; whether it could.
async fn reaches(sb: &Sandbox, work: &Path, host_command: bool, port: u16) -> bool {
    let mut cmd = Command::new("/usr/bin/bash");
    cmd.arg("-c")
        .arg(format!("exec 3<>/dev/tcp/127.0.0.1/{port}"))
        .current_dir(work);
    let limits = ProcessLimits::new();
    let confined = if host_command {
        sb.confine_host(&mut cmd, &limits)
            .expect("a sandbox holds the host's commands")
            .unwrap()
    } else {
        sb.confine(&mut cmd, &limits).unwrap()
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let status = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.status())
        .await
        .expect("in time")
        .unwrap();
    confined.stop().await;
    status.success()
}

#[tokio::test]
async fn the_hosts_git_has_no_network_even_when_the_persons_switch_is_on() {
    let fx = Fx::new();
    let work = fx.p("work");
    repo(&work);
    fx.net.set(Network::On);
    let Some(sb) = fx.sandbox_where(&work, true) else {
        return;
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // The control: the person's switch is On, so the model's command (`confine`) reaches the listener.
    assert!(
        reaches(&sb, &work, false, port).await,
        "the control: with the switch On a command reaches the listener"
    );
    // The host's own git does not, whatever the switch says.
    assert!(
        !reaches(&sb, &work, true, port).await,
        "the host's command must have no network"
    );
    // And the switch itself is untouched by it.
    assert_eq!(fx.net.get(), Network::On);
}

#[tokio::test]
async fn a_sandbox_that_cannot_be_made_stops_the_hosts_git_and_nothing_runs_bare() {
    let fx = Fx::new();
    let work = fx.p("work");
    repo(&work);
    // No namespaces and no helper: no sandbox can be made, so the sandbox itself says `None`.
    let policy = SandboxPolicy::new(&work, fx.p("troot"))
        .with_home(fx.p("home"))
        .with_helper(fx.p("no-such-helper"))
        .without(Guard::Namespaces);
    let sb = adam_confine::sandbox_best_effort(policy);
    assert!(
        matches!(sb.isolation(), adam_workspace::Isolation::None(_)),
        "{}",
        sb.isolation()
    );
    // What a git that ran would leave.
    let trace = fx.p("trace");
    let out = LocalGit::new(&work, None)
        .confined(&host(&sb))
        .env("GIT_TRACE", &trace)
        .args(["ls-files"])
        .output()
        .await;
    let error = out.expect_err("a sandbox that cannot be made stops the git");
    assert!(error.to_string().contains("git was not run"), "{error}");
    assert!(!trace.exists(), "git ran bare");
    // The control: the same command with no sandbox attached runs and leaves the trace.
    let ran = LocalGit::new(&work, None)
        .env("GIT_TRACE", &trace)
        .args(["ls-files"])
        .output()
        .await
        .unwrap();
    assert!(ran.success);
    assert!(
        trace.exists(),
        "the control: git writes its trace when it runs"
    );
}

/// The cost of one `ls-files` in the sandbox against none: `ADAM_HOST_GIT_TIMING_DIR` names a
/// repository (a worktree of a clone, say). Prints the medians; run with `--ignored --nocapture`.
#[tokio::test]
#[ignore = "a measurement, not a check"]
async fn timing_of_ls_files_outside_and_inside_the_sandbox() {
    let dir = PathBuf::from(std::env::var("ADAM_HOST_GIT_TIMING_DIR").expect("a repository"));
    let fx = Fx::new();
    let sb = fx.sandbox(&dir).expect("the full sandbox");
    let mut bare = Vec::new();
    let mut held = Vec::new();
    let args = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let files = LocalGit::new(&dir, None)
        .args(args)
        .output()
        .await
        .unwrap()
        .stdout
        .split(|b| *b == 0)
        .count();
    for _ in 0..15 {
        let t = std::time::Instant::now();
        let out = LocalGit::new(&dir, None).args(args).output().await.unwrap();
        assert!(out.success);
        bare.push(t.elapsed());
        let t = std::time::Instant::now();
        let out = LocalGit::new(&dir, None)
            .confined(&host(&sb))
            .args(args)
            .output()
            .await
            .unwrap();
        assert!(out.success);
        held.push(t.elapsed());
    }
    bare.sort();
    held.sort();
    println!(
        "TIMING ls-files over {files} paths: outside the sandbox median {:?} (min {:?}); in it median {:?} (min {:?})",
        bare[bare.len() / 2],
        bare[0],
        held[held.len() / 2],
        held[0]
    );
}

// ---- the file tools over a real sandbox: never more than without one ---------------------------------------------

fn sh(dir: &Path, script: &str) {
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn person(work: &Path, sandbox: Option<Arc<Sandbox>>) -> PersonDir {
    let person = PersonDir::new(work, std::iter::empty::<&str>()).unwrap();
    match sandbox {
        None => person,
        Some(sandbox) => {
            let admission = Arc::new(adam_admission_local::LocalAdmission::new(
                adam_budget::Budget::UNLIMITED,
            ));
            person.with_governor(Governor::new(admission, sandbox, ProcessLimits::new()))
        }
    }
}

fn ctx() -> ToolCtx {
    ToolCtx::detached("probe", "c1", Arc::new(CollectingSink::new()))
}

/// What `find_files` and `search_files` say of a folder: (is an error, the text).
async fn tools(work: &Path, sandbox: Option<Arc<Sandbox>>) -> [(bool, String); 2] {
    let ws = person(work, sandbox);
    let c = ctx();
    let found = find::find_files(&ws, &c, "*".into(), None, None, None, None)
        .await
        .unwrap();
    let searched = find::search_files(&ws, &c, "KEY".into(), None, None, None, None, None, None)
        .await
        .unwrap();
    [
        (found.is_error, found.content),
        (searched.is_error, searched.content),
    ]
}

/// A repository with an ignore rule in its top, and a folder below it whose ignored file holds a secret.
fn repository_with_a_subfolder(base: &Path) -> PathBuf {
    let top = base.join("repo");
    std::fs::create_dir_all(top.join("sub")).unwrap();
    sh(
        &top,
        "git init -q -b main && printf '*.env\\n' > .gitignore && printf 'ok\\n' > sub/ok.txt && printf 'KEY=1\\n' > sub/secret.env && git add .gitignore sub/ok.txt && git commit -q -m x",
    );
    top.join("sub")
}

/// The reviewer's first case: the project is a **subfolder** of a repository, and the rule that hides `secret.env`
/// is in the parent's `.gitignore`. In the sandbox the repository is not there to be found, so git could not list,
/// and the tools walked the folder and showed the file and its content.
#[tokio::test]
async fn a_subfolder_of_a_repository_keeps_the_parents_ignore_rules_in_the_sandbox() {
    let fx = Fx::new();
    let work = repository_with_a_subfolder(fx.base.path());
    let Some(sb) = fx.sandbox(&work) else { return };
    let bare = tools(&work, None).await;
    assert!(
        bare[0].1.contains("ok.txt") && !bare[0].1.contains("secret.env"),
        "the control: without a sandbox the rule hides it: {bare:?}"
    );
    assert!(!bare[1].1.contains("KEY=1"), "{bare:?}");
    let held = tools(&work, Some(sb)).await;
    assert!(held[0].1.contains("ok.txt"), "{held:?}");
    assert!(
        !held[0].1.contains("secret.env"),
        "the rule of the parent still hides it: {held:?}"
    );
    assert!(
        !held[1].1.contains("KEY=1"),
        "and its content is not read: {held:?}"
    );
    assert_eq!(held, bare, "the same answers");
}

/// The files `ls-files` shows in `work` with git's `HOME` the fixture's, outside the sandbox and in it, sorted.
async fn listed_with_the_persons_home(fx: &Fx, work: &Path, sb: &Arc<Sandbox>) -> (String, String) {
    let ask = |held: bool| {
        let work = work.to_path_buf();
        let home = fx.p("home");
        let sb = sb.clone();
        async move {
            // `XDG_CONFIG_HOME` is where git looks for the default, whatever the machine's own setting is.
            let mut git = LocalGit::new(&work, None)
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", home.join(".config"))
                .args([
                    "ls-files",
                    "-z",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                ]);
            if held {
                git = git.confined(&host(&sb));
            }
            let out = git.output().await.unwrap();
            assert!(out.success, "{}", String::from_utf8_lossy(&out.stderr));
            // The same files; git lists the tracked ones first, and a synthetic index tracks none.
            let mut files: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .split('\0')
                .map(str::to_owned)
                .collect();
            files.sort();
            files.join("|")
        }
    };
    (ask(false).await, ask(true).await)
}

/// The rules the person keeps for every repository, kept as a dotfile manager does (the file is a **link** to one
/// elsewhere), and the repository's own `info/exclude`, hide files inside the sandbox the same way.
#[tokio::test]
async fn the_info_exclude_and_a_global_excludes_file_that_is_a_link_hide_files_in_the_sandbox_too()
{
    let fx = Fx::new();
    let work = repository_with_a_subfolder(fx.base.path());
    let top = work.parent().unwrap().to_path_buf();
    std::fs::write(top.join(".git/info/exclude"), "scratch.txt\n").unwrap();
    std::fs::create_dir_all(fx.p("home/.config/git")).unwrap();
    std::fs::create_dir_all(fx.p("dotfiles")).unwrap();
    std::fs::write(fx.p("dotfiles/ignore"), "*.log\n").unwrap();
    std::os::unix::fs::symlink(fx.p("dotfiles/ignore"), fx.p("home/.config/git/ignore")).unwrap();
    for name in ["scratch.txt", "debug.log", "shown.txt"] {
        std::fs::write(work.join(name), "x").unwrap();
    }
    let Some(sb) = fx.sandbox(&work) else { return };
    let (bare, held) = listed_with_the_persons_home(&fx, &work, &sb).await;
    assert!(
        bare.contains("shown.txt") && !bare.contains("scratch.txt") && !bare.contains("debug.log"),
        "the control: {bare:?}"
    );
    assert_eq!(held, bare);
}

/// `core.excludesFile` named in a configuration that is itself `[include]`d, with `~`: git is asked, nothing is
/// parsed, and the file is given to git in the sandbox whatever its name.
#[tokio::test]
async fn a_global_excludes_file_named_through_an_include_and_a_tilde_hides_files_in_the_sandbox_too()
 {
    let fx = Fx::new();
    let work = repository_with_a_subfolder(fx.base.path());
    std::fs::write(fx.p("home/.gitignore_mine"), "*.log\n").unwrap();
    std::fs::write(fx.p("home/.gitconfig"), "[include]\n\tpath = more\n").unwrap();
    std::fs::write(
        fx.p("home/more"),
        "[core]\n\texcludesfile = ~/.gitignore_mine\n",
    )
    .unwrap();
    for name in ["debug.log", "shown.txt"] {
        std::fs::write(work.join(name), "x").unwrap();
    }
    let Some(sb) = fx.sandbox(&work) else { return };
    let (bare, held) = listed_with_the_persons_home(&fx, &work, &sb).await;
    assert!(
        bare.contains("shown.txt") && !bare.contains("debug.log"),
        "the control: {bare:?}"
    );
    assert_eq!(held, bare);
}

/// The listing of a folder with no repository at all is still a walk: git says so, and the walk is the answer it
/// has always been.
#[tokio::test]
async fn a_folder_that_is_no_repository_is_still_listed_in_the_sandbox() {
    let fx = Fx::new();
    let work = fx.p("plain");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("ok.txt"), "ok").unwrap();
    std::fs::write(work.join("secret.env"), "KEY=1").unwrap();
    std::fs::write(work.join(".gitignore"), "*.env\n").unwrap();
    let Some(sb) = fx.sandbox(&work) else { return };
    let bare = tools(&work, None).await;
    let held = tools(&work, Some(sb)).await;
    assert!(bare[0].1.contains("ok.txt"), "{bare:?}");
    assert_eq!(held, bare);
}

/// The reviewer's second case: a sandbox that cannot be made is attached. The tools say they could not list, and
/// do not walk the folder.
#[tokio::test]
async fn a_sandbox_that_cannot_be_made_is_an_error_for_the_listing_tools_and_never_a_walk() {
    let fx = Fx::new();
    let work = repository_with_a_subfolder(fx.base.path());
    let policy = SandboxPolicy::new(&work, fx.p("troot"))
        .with_home(fx.p("home"))
        .with_helper(fx.p("no-such-helper"))
        .without(Guard::Namespaces);
    let sb = adam_confine::sandbox_best_effort(policy);
    assert!(
        matches!(sb.isolation(), adam_workspace::Isolation::None(_)),
        "{}",
        sb.isolation()
    );
    let held = tools(&work, Some(sb)).await;
    for (is_error, text) in &held {
        assert!(*is_error, "an error, not a listing: {text}");
        assert!(
            !text.contains("secret.env") && !text.contains("KEY=1"),
            "{text}"
        );
    }
    assert!(held[0].1.contains("could not"), "{}", held[0].1);
}

/// A repository inside the folder, a submodule and a repository a command made show **no more** than without a
/// sandbox.
#[tokio::test]
async fn a_nested_repository_and_a_submodule_show_no_more_than_without_a_sandbox() {
    let fx = Fx::new();
    let b = fx.base.path();
    let sm = b.join("sm");
    std::fs::create_dir_all(&sm).unwrap();
    sh(
        &sm,
        "git init -q -b main && printf 'x\\n' > x.txt && git add . && git commit -q -m x",
    );
    let work = b.join("work");
    std::fs::create_dir_all(&work).unwrap();
    sh(
        &work,
        &format!(
            "git init -q -b main && printf '*.env\\n' > .gitignore && printf 'ok\\n' > ok.txt && printf 'K\\n' > s.env && git -c protocol.file.allow=always submodule add -q {} mod && git add . && git commit -q -m x && mkdir nested && cd nested && git init -q && printf 'n\\n' > n.txt",
            sm.display()
        ),
    );
    let Some(sb) = fx.sandbox(&work) else { return };
    let bare = tools(&work, None).await;
    let held = tools(&work, Some(sb)).await;
    let lines =
        |t: &str| -> std::collections::BTreeSet<String> { t.lines().map(str::to_owned).collect() };
    assert!(
        held[0].1.contains("ok.txt") && !held[0].1.contains("s.env"),
        "{held:?}"
    );
    assert!(
        lines(&held[0].1).is_subset(&lines(&bare[0].1)),
        "more than without a sandbox:\nheld: {held:?}\nbare: {bare:?}"
    );
}
