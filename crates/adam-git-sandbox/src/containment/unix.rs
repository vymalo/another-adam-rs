//! Unix: a process group of its own, and `SIGKILL` to the group.

use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;

use rustix::process::{Pid, Signal};
use tokio::process::{Child, Command};

/// The process group of a command: its leader is the command.
#[derive(Debug)]
pub(crate) struct Containment {
    group: Option<Pid>,
}

impl Containment {
    /// Start `command` in a group of its own: what it starts can be killed with it.
    pub(crate) fn start(command: &mut Command) -> io::Result<(Child, Self)> {
        command.process_group(0);
        let child = command.spawn()?;
        let group = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .and_then(Pid::from_raw);
        Ok((child, Self { group }))
    }

    /// `SIGKILL` to the group; one that is already gone is fine.
    pub(crate) fn kill(&self) {
        let Some(group) = self.group else { return };
        match rustix::process::kill_process_group(group, Signal::KILL) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => {}
            Err(e) => tracing::warn!(error = %e, "cannot kill a process group"),
        }
    }
}

/// The signal that ended a command, if one did.
pub(crate) fn exit_signal(status: &ExitStatus) -> Option<i32> {
    status.signal()
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;
    use std::time::Duration;

    use tokio::io::{AsyncBufReadExt as _, BufReader};

    use super::*;

    /// A shell that starts a grandchild, says its id, and waits for it.
    fn tree() -> Command {
        let mut command = Command::new("sh");
        command
            .args(["-c", "sleep 60 & echo $!; wait"])
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    fn alive(pid: i32) -> bool {
        let pid = Pid::from_raw(pid).unwrap();
        rustix::process::test_kill_process(pid).is_ok()
    }

    #[tokio::test]
    async fn killing_the_group_kills_the_child_and_its_grandchild() {
        let (mut child, containment) = Containment::start(&mut tree()).unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let grandchild: i32 = lines.next_line().await.unwrap().unwrap().parse().unwrap();
        assert!(alive(grandchild));

        containment.kill();

        tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .expect("the child ends")
            .unwrap();
        // The grandchild is reparented, and reaped by init or the sandbox's subreaper: wait for it.
        for _ in 0..100 {
            if !alive(grandchild) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the grandchild is still alive");
    }

    #[tokio::test]
    async fn a_command_that_ended_by_a_signal_says_which() {
        let (mut child, containment) =
            Containment::start(Command::new("sh").args(["-c", "kill -9 $$"])).unwrap();
        let status = child.wait().await.unwrap();
        containment.kill();
        assert_eq!(exit_signal(&status), Some(9));
    }
}
