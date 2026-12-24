//! The macOS half of the command sandbox (ADR 0116): Seatbelt, through the system's own
//! `/usr/bin/sandbox-exec`.
//!
//! The profile starts from `(deny default)` and names what a command may do, so what this file does not
//! think of is refused. In short:
//!
//! | | |
//! |---|---|
//! | read | the system, the developer tools, Homebrew's programs, the toolchains of the policy, the work folder |
//! | write | the work folder except its git, and a private temporary and home folder |
//! | reach | nothing with the network off; IP with it on. Never a unix socket, except the resolver's with the network on |
//! | signal, inspect | its own processes |
//! | system services | the user database and the log; not `launchd`, the keychain, the pasteboard or Apple events |
//!
//! Paths reach the profile as parameters (`-D`), never as text, so a folder's name cannot change a rule.
//! Seatbelt compares the real path of a file, so every path is given with its links resolved. The last rule
//! that matches wins: the read-only git rules come after the one that opens the work folder.
//!
//! **Never [`Full`](adam_workspace::Isolation::Full).** There is no process namespace: a process that leaves
//! the command's group can outlive it (still inside the sandbox). Apple also calls `sandbox-exec` deprecated.
//! Both are named in what is missing, so a host does not offer a mode that never asks.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use adam_workspace::{ConfineError, Isolation};
use tokio::process::Command;

use crate::sandbox::{
    Network, RunDir, Sandbox, SandboxPolicy, make_private_dir, root_owned, sweep,
};

/// The system's own, at a path that System Integrity Protection holds.
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// What the machine offers, found once.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    /// The `sandbox-exec` that was shown to work.
    exec: Option<PathBuf>,
    /// Why there is none, in words a person reads.
    notes: Vec<String>,
}

/// The rules that hold for every command.
const BASE: &str = r#"(version 1)
(deny default)
(allow process-exec)
(allow process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow file-map-executable)
(allow file-read* (literal "/"))
(allow file-read-metadata
  (literal "/etc") (literal "/tmp") (literal "/var") (literal "/private") (literal "/private/tmp")
  (literal "/private/var") (literal "/private/var/db") (literal "/dev") (literal "/opt")
  (literal "/Library") (literal "/Library/Preferences") (literal "/Applications") (literal "/Users"))
(allow file-read*
  (subpath "/usr") (subpath "/bin") (subpath "/sbin") (subpath "/System") (subpath "/private/etc")
  (subpath "/private/var/select") (subpath "/private/var/db/timezone") (subpath "/private/var/db/dyld")
  (literal "/private/var/db/xcode_select_link")
  (subpath "/Library/Apple") (subpath "/Library/Developer") (subpath "/Library/Frameworks")
  (subpath "/Library/Java") (literal "/Library/Preferences/com.apple.dt.Xcode.plist"))
(deny file-read* (subpath "/System/Volumes/Data") (subpath "/usr/local/var") (subpath "/usr/local/etc"))
(allow file-read* file-write-data file-ioctl
  (literal "/dev/null") (literal "/dev/zero") (literal "/dev/dtracehelper"))
(allow file-read* (literal "/dev/random") (literal "/dev/urandom"))
(allow file-read* file-write-data
  (literal "/dev/stdin") (literal "/dev/stdout") (literal "/dev/stderr") (subpath "/dev/fd"))
(allow sysctl-read
  (sysctl-name-prefix "hw.") (sysctl-name-prefix "machdep.") (sysctl-name-prefix "sysctl.")
  (sysctl-name-prefix "kern.os") (sysctl-name "kern.version") (sysctl-name "kern.hostname")
  (sysctl-name "kern.argmax") (sysctl-name "kern.maxfiles") (sysctl-name "kern.maxfilesperproc")
  (sysctl-name "kern.maxproc") (sysctl-name "kern.maxprocperuid") (sysctl-name "kern.ngroups")
  (sysctl-name "kern.boottime") (sysctl-name "kern.clockrate") (sysctl-name "kern.usrstack64")
  (sysctl-name "kern.secure_kernel") (sysctl-name "kern.iossupportversion") (sysctl-name "vm.loadavg"))
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.system.opendirectoryd.membership")
  (global-name "com.apple.system.logger"))
(allow ipc-posix-shm-read* (ipc-posix-name "apple.shm.notification_center"))
"#;

/// Added with the network on: IP in both directions, the resolver, and the check of certificates.
const NETWORK: &str = r#"(allow system-socket (socket-domain AF_INET) (socket-domain AF_INET6))
(allow network-outbound (remote ip))
(allow network-bind (local ip))
(allow network-inbound (local ip))
(allow network-outbound (literal "/private/var/run/mDNSResponder"))
(allow system-socket (socket-domain AF_UNIX))
(allow file-read-metadata (literal "/private/var/run"))
(allow mach-lookup
  (global-name "com.apple.trustd") (global-name "com.apple.trustd.agent")
  (global-name "com.apple.SystemConfiguration.configd")
  (global-name "com.apple.SystemConfiguration.DNSConfiguration"))
"#;

/// A profile being written: its text, and the paths it names by parameter.
struct Profile {
    text: String,
    paths: Vec<PathBuf>,
}

impl Profile {
    fn new() -> Self {
        Self {
            text: BASE.to_owned(),
            paths: Vec::new(),
        }
    }

    /// `(<what> (<filter> <path>))`, the path as a parameter.
    fn rule(&mut self, what: &str, filter: &str, path: &Path) {
        let n = self.paths.iter().position(|p| p == path);
        let n = n.unwrap_or_else(|| {
            self.paths.push(path.to_path_buf());
            self.paths.len() - 1
        });
        self.text
            .push_str(&format!("({what} ({filter} (param \"P{n}\")))\n"));
    }

    /// The folders that lead to `path` may be looked at (not listed), which resolving a path needs.
    fn way_to(&mut self, path: &Path) {
        for dir in path.ancestors().skip(1) {
            self.rule("allow file-read-metadata", "literal", dir);
        }
    }

    /// `path` may be read, whole. Where a link leads there, the link too.
    fn read(&mut self, path: &Path) {
        let Ok(real) = std::fs::canonicalize(path) else {
            return;
        };
        self.way_to(path);
        self.rule("allow file-read*", "subpath", &real);
        if real != path {
            self.rule("allow file-read*", "literal", path);
            self.way_to(&real);
        }
    }

    /// `path`, a real path, may be read and written, whole.
    fn write(&mut self, path: &Path) {
        self.way_to(path);
        self.rule("allow file-read* file-write*", "subpath", path);
    }

    /// `sandbox-exec`'s arguments up to the program.
    fn args(self) -> Vec<OsString> {
        let mut args = Vec::new();
        for (n, path) in self.paths.into_iter().enumerate() {
            let mut value = OsString::from(format!("P{n}="));
            value.push(path);
            args.push("-D".into());
            args.push(value);
        }
        args.push("-p".into());
        args.push(self.text.into());
        args.push("--".into());
        args
    }
}

/// The developer tools that `xcode-select` chose: the whole Xcode, when they are in one.
fn developer_tools() -> Option<PathBuf> {
    let chosen = std::fs::canonicalize("/var/db/xcode_select_link").ok()?;
    let app = chosen
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"));
    Some(app.map_or_else(|| chosen.clone(), Path::to_path_buf))
}

impl Sandbox {
    /// [`sandbox_best_effort`](crate::sandbox_best_effort), not shared.
    #[must_use]
    pub fn detect(policy: SandboxPolicy) -> Self {
        // What a process that is gone left in the temporary root goes, if the root is ours.
        if make_private_dir(&policy.temp_root, "probe-check")
            .and_then(std::fs::remove_dir_all)
            .is_ok()
        {
            sweep(&policy.temp_root);
        }
        let exec = policy.wrapper().unwrap_or_else(|| SANDBOX_EXEC.into());
        let mut sandbox = Self {
            policy,
            found: Found {
                exec: None,
                notes: Vec::new(),
            },
        };
        if !root_owned(&exec) {
            sandbox.found.notes.push(format!(
                "{} is not there, or is not owned by root alone",
                exec.display()
            ));
            return sandbox;
        }
        sandbox.found.exec = Some(exec.clone());
        if let Err(why) = sandbox.probe() {
            sandbox.found.exec = None;
            sandbox
                .found
                .notes
                .push(format!("{}: {why}", exec.display()));
        }
        sandbox
    }

    /// Run the real wrapper on canaries. The command must run and write in its own folder, and must not read a
    /// file outside, write beside it, or connect to a port this process listens on.
    fn probe(&self) -> Result<(), String> {
        let text = |e: io::Error| e.to_string();
        let run = RunDir::make(&self.policy.temp_root)
            .map_err(|e| format!("no private directory: {e}"))?;
        for dir in ["tmp", "home"] {
            std::fs::create_dir(run.path.join(dir)).map_err(text)?;
        }
        let canary = run.path.join("canary");
        std::fs::write(&canary, b"x").map_err(text)?;
        let listener = TcpListener::bind("127.0.0.1:0").map_err(text)?;
        let port = listener.local_addr().map_err(text)?.port();
        let script = r#"
            echo ok > "$1/tmp/ran" || exit 10
            if cat "$1/canary"; then exit 11; fi
            if echo y > "$1/beside"; then exit 12; fi
            if (exec 3<>"/dev/tcp/127.0.0.1/$2"); then exit 13; fi
            exit 0"#;
        let args: Vec<OsString> = vec![
            "-c".into(),
            script.into(),
            "probe".into(),
            run.path.clone().into(),
            port.to_string().into(),
        ];
        let work = self.canonical_work();
        let out = self
            .wrap(
                OsStr::new("/bin/bash"),
                &args,
                &work,
                Network::Off,
                &run,
                &BTreeMap::new(),
            )
            .map_err(|e| e.to_string())?
            .as_std_mut()
            .output()
            .map_err(|e| format!("cannot start: {e}"))?;
        let ran = run.path.join("tmp/ran").is_file();
        let beside = run.path.join("beside").exists();
        if out.status.success() && ran && !beside {
            return Ok(());
        }
        Err(format!(
            "the canary check failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }

    /// The command that runs `program` in the sandbox.
    pub(crate) fn wrap(
        &self,
        program: &OsStr,
        args: &[OsString],
        cwd: &Path,
        network: Network,
        run: &RunDir,
        env: &BTreeMap<OsString, OsString>,
    ) -> Result<Command, ConfineError> {
        let Some(exec) = &self.found.exec else {
            return Err(ConfineError::Unavailable("no sandbox backend".to_owned()));
        };
        let unavailable = |e: io::Error| {
            ConfineError::Unavailable(format!("cannot resolve the sandbox's folders: {e}"))
        };
        let work = std::fs::canonicalize(&self.policy.work).map_err(unavailable)?;
        let private = std::fs::canonicalize(&run.path).map_err(unavailable)?;

        let mut profile = Profile::new();
        if let Some(tools) = developer_tools() {
            profile.read(&tools);
        }
        for path in &self.policy.read {
            profile.read(path);
        }
        for (from, _) in &run.extra_ro {
            profile.read(from);
        }
        for path in self.policy.git.read_dirs() {
            profile.read(&path);
        }
        profile.write(&work);
        profile.write(&private.join("tmp"));
        profile.write(&private.join("home"));
        // The folder's git is read-only, whole. The folder itself may not be moved either: it would take its
        // git to where no rule names it.
        for (path, _) in self.policy.git.ro_binds() {
            let real = std::fs::canonicalize(&path).unwrap_or(path);
            profile.rule("deny file-write*", "subpath", &real);
        }
        profile.rule("deny file-write-unlink", "literal", &work);
        if network == Network::On {
            profile.text.push_str(NETWORK);
        }

        let mut cmd = Command::new(exec);
        cmd.args(profile.args()).arg(program).args(args);
        cmd.current_dir(cwd).env_clear().envs(env);
        Ok(cmd)
    }

    /// What was trusted at start is looked at again when it is used.
    pub(crate) fn recheck(&self) -> Result<(), ConfineError> {
        match &self.found.exec {
            Some(exec) if !root_owned(exec) => Err(ConfineError::Unavailable(format!(
                "the command was not run: {} is gone, or is no longer root's alone",
                exec.display()
            ))),
            _ => Ok(()),
        }
    }

    /// The home folder and `/tmp` keep their own paths: there is no mount namespace on macOS.
    pub(crate) fn namespaced(&self) -> bool {
        false
    }

    /// What this system holds, before what the policy adds.
    pub(crate) fn system_isolation(&self) -> Result<Vec<String>, Isolation> {
        if self.found.exec.is_none() {
            return Err(Isolation::None(format!(
                "Seatbelt does not work here: {}",
                self.found.notes.join("; ")
            )));
        }
        Ok(vec![
            "a process namespace: a process that leaves the command's group can outlive it, still inside the sandbox"
                .to_owned(),
            "a size limit on the private temporary and home folders".to_owned(),
            "a supported interface: Apple calls sandbox-exec deprecated".to_owned(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_a_parameter_and_never_text_of_the_profile() {
        let mut p = Profile::new();
        let odd = Path::new("/w/\")(allow default)(\"");
        p.write(odd);
        p.write(odd);
        assert!(!p.text.contains("allow default"));
        let args = p.args();
        let named = args
            .iter()
            .filter(|a| a.to_string_lossy().contains("allow default"))
            .count();
        assert_eq!(named, 1, "one parameter for one path");
        assert_eq!(args.last().map(OsString::as_os_str), Some(OsStr::new("--")));
    }
}
