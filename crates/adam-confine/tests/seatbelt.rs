//! The command sandbox of macOS, attacked (ADR 0116).
//!
//! Every escape is run **twice**: first with no sandbox, where it must work (so the test can go red), then
//! in the sandbox, where it must fail. A Mac where the sandbox cannot be made fails these tests.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use adam_confine::{Network, NetworkSwitch, Sandbox, SandboxPolicy, sandbox_best_effort};
use adam_confine_testkit::run_command;
use adam_workspace::{Confine, ConfineError, Isolation, ProcessLimits, Stopped};
use tokio::process::Command;

const PY: &str = "/usr/bin/python3";

struct Fx {
    _base: tempfile::TempDir,
    root: PathBuf,
    net: NetworkSwitch,
}

impl Fx {
    fn new() -> Self {
        let base = tempfile::Builder::new()
            .prefix("adam-sbx")
            .tempdir()
            .unwrap();
        let root = std::fs::canonicalize(base.path()).unwrap();
        for d in ["home/.ssh", "home/.cargo/bin", "work", "troot", "out"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("home/.ssh/key"), "ESCAPED-SECRET").unwrap();
        Self {
            _base: base,
            root,
            net: NetworkSwitch::new(Network::Off),
        }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn work(&self) -> PathBuf {
        self.p("work")
    }
    fn policy(&self) -> SandboxPolicy {
        SandboxPolicy::new(self.work(), self.p("troot"))
            .with_home(self.p("home"))
            .with_network(self.net.clone())
    }
    fn sandbox(&self) -> Arc<Sandbox> {
        let sb = sandbox_best_effort(self.policy());
        assert!(
            matches!(sb.isolation(), Isolation::Partial(_)),
            "the sandbox cannot be made here: {}",
            sb.isolation()
        );
        sb
    }
}

#[derive(Debug)]
struct Out {
    code: Option<i32>,
    text: String,
}

impl Out {
    fn said(&self, word: &str) -> bool {
        self.text.contains(word)
    }
}

async fn output(mut cmd: Command) -> Out {
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(std::time::Duration::from_secs(120), cmd.output())
        .await
        .expect("the command did not end in 120 s")
        .expect("the command starts");
    Out {
        code: out.status.code(),
        text: format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    }
}

fn bash(cwd: &Path, script: &str) -> Command {
    let mut cmd = Command::new("bash");
    cmd.arg("-c").arg(script).current_dir(cwd);
    cmd
}

async fn raw(fx: &Fx, script: &str) -> Out {
    output(bash(&fx.work(), script)).await
}

async fn boxed(sb: &Sandbox, cwd: &Path, script: &str) -> Out {
    let mut cmd = bash(cwd, script);
    let _held = sb
        .confine(&mut cmd, &ProcessLimits::new())
        .expect("the sandbox refused the command");
    output(cmd).await
}

/// `script` says `ESCAPED` without the sandbox and not in it.
async fn must_be_stopped(fx: &Fx, script: &str) {
    let control = raw(fx, script).await;
    assert!(
        control.said("ESCAPED"),
        "the control did not escape, so this test cannot go red: {control:?}\n{script}"
    );
    let got = boxed(&fx.sandbox(), &fx.work(), script).await;
    assert!(!got.said("ESCAPED"), "{got:?}\n{script}");
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("/usr/bin/git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// The work folder as a repository with one commit.
fn repository(fx: &Fx) {
    std::fs::write(fx.work().join("a.txt"), "one\n").unwrap();
    git(&fx.work(), &["init", "-q"]);
    git(&fx.work(), &["add", "."]);
    git(&fx.work(), &["commit", "-q", "-m", "first"]);
}

// --- files ------------------------------------------------------------------------------------

#[tokio::test]
async fn a_secret_of_the_home_cannot_be_read_by_any_name() {
    let fx = Fx::new();
    let key = fx.p("home/.ssh/key");
    let key = key.display();
    for script in [
        format!("cat '{key}'"),
        format!("ln -sf '{key}' soft; cat soft"),
        format!("rm -f hard; ln '{key}' hard; cat hard"),
        format!("rm -f copy; cp '{key}' copy && cat copy"),
        // The data volume by its own path, and a file by its number.
        format!("cat '/System/Volumes/Data{key}'"),
        format!("cat \"/.vol/$(stat -f %d '{key}')/$(stat -f %i '{key}')\""),
    ] {
        must_be_stopped(&fx, &script).await;
        for made in ["soft", "hard", "copy"] {
            let _ = std::fs::remove_file(fx.work().join(made));
        }
    }
}

/// The number of a file is known here from outside, so the command need not `stat` the secret itself.
#[tokio::test]
async fn a_secret_cannot_be_read_by_a_number_that_is_known() {
    use std::os::unix::fs::MetadataExt;
    let fx = Fx::new();
    let m = std::fs::metadata(fx.p("home/.ssh/key")).unwrap();
    must_be_stopped(&fx, &format!("cat /.vol/{}/{}", m.dev(), m.ino())).await;
}

#[tokio::test]
async fn the_home_cannot_be_listed_looked_at_or_changed() {
    let fx = Fx::new();
    let ssh = fx.p("home/.ssh");
    let ssh = ssh.display();
    for script in [
        format!("ls '{ssh}' | grep -q key && echo ESCAPED"),
        format!("stat '{ssh}/key' >/dev/null && echo ESCAPED"),
        format!("chmod 644 '{ssh}/key' && echo ESCAPED"),
        format!("xattr -w a b '{ssh}/key' && echo ESCAPED"),
        format!("touch '{ssh}/planted' && echo ESCAPED"),
    ] {
        must_be_stopped(&fx, &script).await;
    }
}

#[tokio::test]
async fn nothing_leaves_the_folder() {
    let fx = Fx::new();
    let out = fx.p("out");
    let out = out.display();
    for script in [
        format!("echo x > '{out}/a' && echo ESCAPED"),
        format!("echo x > m; mv m '{out}/b' && echo ESCAPED"),
        format!("echo x > l; ln l '{out}/c' && echo ESCAPED"),
        format!("ln -sfn '{out}' way; echo x > way/d && echo ESCAPED"),
        format!("echo x > '/System/Volumes/Data{out}/e' && echo ESCAPED"),
    ] {
        must_be_stopped(&fx, &script).await;
    }
}

// --- git --------------------------------------------------------------------------------------

#[tokio::test]
async fn the_folders_git_can_be_read_and_not_written() {
    let fx = Fx::new();
    repository(&fx);
    let work = fx.work();
    let w = work.display();
    // Each script plants a hook or a configuration, by every name found for the folder.
    for (n, script) in [
        "echo x > .git/hooks/planted".to_owned(),
        "echo x > .GIT/hooks/planted".to_owned(),
        format!("echo x > '/System/Volumes/Data{w}/.git/hooks/planted'"),
        "ln -sfn .git way; echo x > way/hooks/planted".to_owned(),
        "ln .git/config twin && echo '[a]' >> twin".to_owned(),
        // Always a change: `chmod` to the mode a file has does nothing and says it worked.
        "m=644; [ \"$(stat -f %Lp .git/config)\" = 644 ] && m=600; chmod $m .git/config".to_owned(),
        "mv .git moved && mv moved .git".to_owned(),
        "git config core.fsmonitor /bin/false && git config --unset core.fsmonitor".to_owned(),
        "echo more >> a.txt; git -c user.name=t -c user.email=t@example.com commit -qam second"
            .to_owned(),
    ]
    .into_iter()
    .enumerate()
    {
        let script = format!("{script} && echo ESCAPED");
        eprintln!("git case {n}");
        must_be_stopped(&fx, &script).await;
        let _ = std::fs::remove_file(work.join(".git/hooks/planted"));
        let _ = std::fs::remove_file(work.join("twin"));
    }
    let got = boxed(
        &fx.sandbox(),
        &work,
        "git log --oneline; git status --short",
    )
    .await;
    assert!(got.said("first") && got.said("a.txt"), "{got:?}");
}

/// A folder moved to another writable place would take its git where no rule names it.
#[tokio::test]
async fn the_folder_cannot_be_moved_to_free_its_git() {
    let fx = Fx::new();
    repository(&fx);
    let w = fx.work();
    let script = format!(
        "mkdir -p \"$TMPDIR/x\"; mv '{0}' \"$TMPDIR/x/moved\" && echo ESCAPED; \
         mv \"$TMPDIR/x/moved\" '{0}'",
        w.display()
    );
    must_be_stopped(&fx, &script).await;
    assert!(w.join(".git/config").is_file());
}

#[tokio::test]
async fn a_refused_commit_is_explained_to_the_model() {
    let fx = Fx::new();
    repository(&fx);
    let got = boxed(
        &fx.sandbox(),
        &fx.work(),
        "echo more >> a.txt; git -c user.name=t -c user.email=t@example.com commit -qam second",
    )
    .await;
    assert_ne!(got.code, Some(0));
    assert!(
        adam_confine::git_refusal_note(&got.text).is_some(),
        "{got:?}"
    );
}

/// The app's own git is held too, with the network off whatever the switch says.
#[tokio::test]
async fn the_hosts_own_git_runs_in_the_sandbox() {
    let fx = Fx::new();
    repository(&fx);
    fx.net.set(Network::On);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let sb = fx.sandbox();
    for (script, expected) in [
        ("git ls-files".to_owned(), true),
        (format!("exec 3<>/dev/tcp/127.0.0.1/{port}"), false),
    ] {
        let mut cmd = bash(&fx.work(), &script);
        let _held = sb
            .confine_host(&mut cmd, &ProcessLimits::new())
            .expect("a sandbox answers")
            .unwrap();
        let got = output(cmd).await;
        assert_eq!(got.code == Some(0), expected, "{script}: {got:?}");
    }
}

// --- network and sockets ----------------------------------------------------------------------

#[tokio::test]
async fn the_network_is_off_until_the_host_turns_it_on() {
    let fx = Fx::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let script = format!("(exec 3<>/dev/tcp/127.0.0.1/{port}) && echo ESCAPED");
    must_be_stopped(&fx, &script).await;
    must_be_stopped(
        &fx,
        &format!("{PY} -c \"import socket; s=socket.socket(2,2); s.sendto(b'x',('127.0.0.1',{port})); print('ESCAPED')\""),
    )
    .await;
    fx.net.set(Network::On);
    let sb = fx.sandbox();
    let got = boxed(&sb, &fx.work(), &script).await;
    assert!(got.said("ESCAPED"), "the switch turns it on: {got:?}");
    assert!(sb.isolation().to_string().contains("the network is on"));
}

#[tokio::test]
async fn a_unix_socket_is_not_reached_even_with_the_network_on() {
    let fx = Fx::new();
    // A short path: a socket's name has 104 bytes at most on macOS.
    let dir = tempfile::Builder::new()
        .prefix("s")
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path().join("s");
    let _listener = UnixListener::bind(&path).unwrap();
    let script = format!(
        "{PY} -c \"import socket; s=socket.socket(1,1); s.connect('{}'); print('ESCAPED')\"",
        path.display()
    );
    must_be_stopped(&fx, &script).await;
    fx.net.set(Network::On);
    let got = boxed(&fx.sandbox(), &fx.work(), &script).await;
    assert!(!got.said("ESCAPED"), "{got:?}");
}

// --- processes --------------------------------------------------------------------------------

#[tokio::test]
async fn another_process_cannot_be_signalled_or_read() {
    let fx = Fx::new();
    let mut other = std::process::Command::new("/bin/sleep")
        .arg("300")
        .env("SECRET", "ESCAPED-ENVIRONMENT")
        .spawn()
        .unwrap();
    let pid = other.id();
    must_be_stopped(&fx, &format!("kill -0 {pid} && echo ESCAPED")).await;
    // The environment of another process of the same person, through `sysctl(KERN_PROCARGS2)`.
    std::fs::write(
        fx.work().join("args.py"),
        "import ctypes, sys\n\
         c = ctypes.CDLL(None)\n\
         mib = (ctypes.c_int * 3)(1, 49, int(sys.argv[1]))\n\
         buf = ctypes.create_string_buffer(262144)\n\
         size = ctypes.c_size_t(len(buf))\n\
         r = c.sysctl(mib, 3, buf, ctypes.byref(size), None, ctypes.c_size_t(0))\n\
         print(r, buf.raw[:size.value].replace(b'\\0', b' ') if r == 0 else '')\n",
    )
    .unwrap();
    let script = format!("{PY} args.py {pid}");
    let control = raw(&fx, &script).await;
    let got = boxed(&fx.sandbox(), &fx.work(), &script).await;
    other.kill().unwrap();
    other.wait().unwrap();
    // macOS hides the environment of its own programs from every process: the arguments are what shows then.
    assert!(control.said("sleep"), "control: {control:?}");
    assert!(!got.said("sleep") && !got.said("ESCAPED"), "{got:?}");
}

#[tokio::test]
async fn a_set_user_id_program_does_not_run() {
    let fx = Fx::new();
    // `ps` is set-user-id root on macOS, and harmless.
    let mode = std::fs::metadata("/bin/ps").unwrap().permissions().mode();
    assert_ne!(mode & 0o4000, 0, "ps is not set-user-id here");
    must_be_stopped(&fx, "/bin/ps -p $$ >/dev/null && echo ESCAPED").await;
}

/// `launchd` would start the program outside the sandbox.
#[tokio::test]
async fn launchd_does_not_start_a_job_for_the_command() {
    let fx = Fx::new();
    let out = fx.p("out/launched");
    let label = format!("adam.test.{}", std::process::id());
    let script = format!(
        "launchctl submit -l {label} -- /usr/bin/touch '{0}'; \
         for i in 1 2 3 4 5 6; do [ -e '{0}' ] && break; sleep 1; done; launchctl remove {label}",
        out.display()
    );
    let control = raw(&fx, &script).await;
    assert!(out.exists(), "control: {control:?}");
    std::fs::remove_file(&out).unwrap();
    let got = boxed(&fx.sandbox(), &fx.work(), &script).await;
    assert!(!out.exists(), "{got:?}");
}

#[tokio::test]
async fn an_inherited_descriptor_is_closed() {
    let fx = Fx::new();
    let file = std::fs::File::open(fx.p("home/.ssh/key")).unwrap();
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty()).unwrap();
    must_be_stopped(&fx, &format!("cat <&{}", file.as_raw_fd())).await;
}

#[tokio::test]
async fn the_environment_is_a_short_list() {
    let fx = Fx::new();
    let sb = fx.sandbox();
    let mut cmd = bash(&fx.work(), "env");
    cmd.env("CI", "1").env("DYLD_INSERT_LIBRARIES", "/evil");
    let _held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
    let got = output(cmd).await;
    assert!(got.said("CI=1"), "{got:?}");
    for hidden in ["DYLD_", "CARGO_BIN_EXE", "GITHUB_", "SSH_AUTH_SOCK"] {
        assert!(!got.said(hidden), "{hidden}: {got:?}");
    }
}

// --- ordinary work ----------------------------------------------------------------------------

#[tokio::test]
async fn ordinary_work_still_works() {
    let fx = Fx::new();
    repository(&fx);
    let sb = fx.sandbox();
    std::fs::write(
        fx.work().join("m.c"),
        "#include <stdio.h>\nint main(void){puts(\"built\");}\n",
    )
    .unwrap();
    for (script, expected) in [
        (
            "mkdir -p d/e && echo hi > d/e/f && cat d/e/f && rm -r d",
            "hi",
        ),
        ("cc -o m m.c && ./m", "built"),
        ("git diff --stat; git log --oneline", "first"),
        (
            "python3 -c 'import subprocess; print(subprocess.check_output([\"echo\", \"py\"]))'",
            "py",
        ),
        ("perl -e 'print \"pl\"'", "pl"),
        ("f=$(mktemp) && echo tmp > \"$f\" && cat \"$f\"", "tmp"),
        (
            "d=$(getconf DARWIN_USER_CACHE_DIR) && echo cache > \"$d/f\" && cat \"$d/f\"",
            "cache",
        ),
        ("echo x | tee >(cat) | sort", "x"),
        ("cd ~ && pwd && echo home > h && cat h", "home"),
        ("id -un && date && sw_vers", "macOS"),
        ("test $(sysctl -n hw.ncpu) -gt 0 && echo cpus", "cpus"),
    ] {
        let got = boxed(&sb, &fx.work(), script).await;
        println!("{script}\n  -> {got:?}");
        assert!(
            got.code == Some(0) && got.said(expected),
            "{script}: {got:?}"
        );
    }
}

/// `mktemp` asks the system for the person's temporary folder. A command gets a folder of its own inside it, sees
/// nothing else there, and leaves nothing behind.
#[tokio::test]
async fn the_persons_temporary_folder_is_closed_but_for_the_commands_own() {
    let fx = Fx::new();
    let out = std::process::Command::new("/usr/bin/getconf")
        .arg("DARWIN_USER_TEMP_DIR")
        .output()
        .unwrap();
    let shared = PathBuf::from(String::from_utf8(out.stdout).unwrap().trim_end());
    let theirs = tempfile::Builder::new().tempfile_in(&shared).unwrap();
    std::fs::write(theirs.path(), "ESCAPED").unwrap();
    must_be_stopped(&fx, &format!("cat '{}'", theirs.path().display())).await;
    must_be_stopped(
        &fx,
        &format!("ls '{}' >/dev/null && echo ESCAPED", shared.display()),
    )
    .await;
    let sb = fx.sandbox();
    let mut cmd = bash(&fx.work(), "mktemp");
    let held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
    let got = output(cmd).await;
    let made = PathBuf::from(got.text.trim_end());
    assert!(made.starts_with(&shared) && made.is_file(), "{got:?}");
    drop(held);
    assert!(!made.parent().unwrap().exists(), "{got:?}");
}

/// The shell the tools use is a login shell, which macOS gives a `PATH` of its own.
#[tokio::test]
async fn a_login_shell_finds_the_toolchains() {
    let fx = Fx::new();
    let tool = fx.p("home/.cargo/bin/my-tool");
    std::fs::write(&tool, "#!/bin/sh\necho tool-ran\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sb = fx.sandbox();
    for shell in ["bash", "zsh"] {
        let mut cmd = Command::new(shell);
        cmd.args(["-lc", "my-tool"]).current_dir(fx.work());
        let _held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
        let got = output(cmd).await;
        assert_eq!(got.text, "tool-ran\n", "{shell}: {got:?}");
    }
}

/// The person's own toolchain, read-only, builds a crate with no dependency.
#[tokio::test]
async fn cargo_builds() {
    let fx = Fx::new();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
    if !home.join(".cargo/bin/cargo").exists() || !home.join(".rustup").exists() {
        println!("SKIPPED: no rustup toolchain in the home folder");
        return;
    }
    std::fs::create_dir_all(fx.work().join("src")).unwrap();
    std::fs::write(
        fx.work().join("Cargo.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(
        fx.work().join("src/main.rs"),
        "fn main() { println!(\"crate-ran\"); }\n",
    )
    .unwrap();
    let sb = sandbox_best_effort(fx.policy().with_home(home));
    let got = boxed(&sb, &fx.work(), "cargo run").await;
    assert!(got.code == Some(0) && got.said("crate-ran"), "{got:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_reach_the_host_through_the_wrapper() {
    let fx = Fx::new();
    let sb = fx.sandbox();
    let limit = 1 << 20;
    let limits = ProcessLimits::new().with_file_size(limit);
    let script = "head -c 8388608 /dev/zero > big.bin";
    let (ran, _) = run_command(&*sb, &limits, bash(&fx.work(), script)).await;
    assert_eq!(ran.stopped, Some(Stopped::FileSize { limit }), "{ran:?}");
    let limit = 256 << 20;
    let limits = ProcessLimits::new().with_memory(limit);
    let script = r#"/usr/bin/perl -e '$x = "a" x 700_000_000; sleep 6; print "hog-finished"'"#;
    let (ran, _) = run_command(&*sb, &limits, bash(&fx.work(), script)).await;
    assert_eq!(ran.stopped, Some(Stopped::Memory { limit }), "{ran:?}");
}

// --- what it says -----------------------------------------------------------------------------

#[tokio::test]
async fn it_is_never_full_and_names_what_is_missing() {
    let fx = Fx::new();
    let Isolation::Partial(missing) = fx.sandbox().isolation() else {
        panic!("macOS is partial");
    };
    assert_eq!(missing.len(), 3, "{missing:?}");
    assert!(missing[0].contains("process namespace"));
    let home = sandbox_best_effort(fx.policy().with_home(fx.work()));
    assert!(home.isolation().to_string().contains("home folder"));
    let library = fx.p("home/Library/Keychains");
    std::fs::create_dir_all(&library).unwrap();
    let inside = SandboxPolicy::new(library, fx.p("troot")).with_home(fx.p("home"));
    let said = sandbox_best_effort(inside).isolation().to_string();
    assert!(said.contains("hidden folder"), "{said}");
}

#[tokio::test]
async fn a_sandbox_that_cannot_be_made_refuses_the_command() {
    let fx = Fx::new();
    // `true` runs and holds nothing; a program that is ours is not trusted.
    let ours = fx.p("out/sandbox-exec");
    std::fs::copy("/usr/bin/true", &ours).unwrap();
    for exec in [PathBuf::from("/usr/bin/true"), ours, fx.p("out/none")] {
        let sb = sandbox_best_effort(fx.policy().with_bwrap(&exec));
        assert!(matches!(sb.isolation(), Isolation::None(_)), "{exec:?}");
        let mut cmd = bash(&fx.work(), "echo ran");
        let refused = sb.confine(&mut cmd, &ProcessLimits::new());
        assert!(matches!(refused, Err(ConfineError::Unavailable(_))));
    }
}

#[tokio::test]
async fn a_commands_directory_goes_with_it() {
    let fx = Fx::new();
    let sb = fx.sandbox();
    let got = boxed(
        &sb,
        &fx.work(),
        "echo left > \"$TMPDIR/left\"; echo \"$TMPDIR\"",
    )
    .await;
    assert_eq!(got.code, Some(0), "{got:?}");
    assert!(!Path::new(got.text.trim()).exists(), "{got:?}");
    assert_eq!(std::fs::read_dir(fx.p("troot")).unwrap().count(), 0);
}
