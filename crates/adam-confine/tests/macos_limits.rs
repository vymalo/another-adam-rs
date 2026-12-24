//! The limits of macOS on real commands (ADR 0065). Each stop has its control: the same command, not
//! confined, runs to its end.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use adam_confine::DarwinBackground;
use adam_confine_testkit::{run, run_command};
use adam_workspace::{Confine, Enforcement, NoConfine, ProcessLimits, Stopped};
use tokio::process::Command;

const MIB: u64 = 1 << 20;

/// Takes 700 MB, holds it for longer than the watchdog's interval, and says it finished.
const HOG: &str = r#"$x = "a" x 700_000_000; sleep 6; print "hog-finished\n";"#;
/// The same with 60 MB: in the background, a slow Mac takes over a minute to fill 700 MB.
const SMALL: &str = r#"$x = "a" x 60_000_000; sleep 6; print "hog-finished\n";"#;

fn perl(script: &str) -> Command {
    let mut cmd = Command::new("/usr/bin/perl");
    cmd.arg("-e").arg(script);
    cmd
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_over_its_memory_is_stopped_and_says_so() {
    let limits = ProcessLimits::new().with_memory(256 * MIB);
    let (free, _) = run_command(&NoConfine, &limits, perl(HOG)).await;
    assert!(free.stdout.contains("hog-finished"), "control: {free:?}");
    let (held, _) = run_command(&DarwinBackground::new(), &limits, perl(HOG)).await;
    assert!(!held.stdout.contains("hog-finished"), "{held:?}");
    assert_eq!(
        held.stopped,
        Some(Stopped::Memory { limit: 256 * MIB }),
        "{held:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_in_a_session_of_its_own_counts_and_is_stopped_too() {
    let dir = tempfile::tempdir().unwrap();
    let limits = ProcessLimits::new().with_memory(256 * MIB);
    let script = format!(
        "use POSIX; if (!fork) {{ POSIX::setsid(); {HOG} open(F, '>', 'child-finished'); exit 0 }} wait;"
    );
    let mut cmd = perl(&script);
    cmd.current_dir(dir.path());
    let (held, _) = run_command(&DarwinBackground::new(), &limits, cmd).await;
    assert_eq!(
        held.stopped,
        Some(Stopped::Memory { limit: 256 * MIB }),
        "{held:?}"
    );
    tokio::time::sleep(std::time::Duration::from_secs(7)).await;
    assert!(!dir.path().join("child-finished").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_under_its_memory_is_left_alone() {
    let limits = ProcessLimits::new().with_memory(256 * MIB);
    let (ran, _) = run_command(&DarwinBackground::new(), &limits, perl(SMALL)).await;
    assert!(ran.stdout.contains("hog-finished"), "{ran:?}");
    assert_eq!(ran.stopped, None);
}

/// `getpriority(PRIO_DARWIN_PROCESS, 0)` is 1 for a process in the background, and a child inherits it.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_and_its_children_run_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    let limits = ProcessLimits::new();
    let ask = r#"/usr/bin/perl -e 'print "bg=", getpriority(4, 0), "\n"'; echo after"#;
    let (free, _) = run(&NoConfine, &limits, dir.path(), ask).await;
    assert!(free.stdout.contains("bg=0"), "control: {free:?}");
    let (held, _) = run(&DarwinBackground::new(), &limits, dir.path(), ask).await;
    assert!(held.stdout.contains("bg=1"), "{held:?}");
}

#[test]
fn it_says_what_it_does_not_enforce() {
    let Enforcement::Partial(missing) = DarwinBackground::new().describe() else {
        panic!("the macOS limits are partial");
    };
    assert_eq!(missing.len(), 3);
    assert!(missing.iter().any(|m| m.starts_with("memory between")));
}
