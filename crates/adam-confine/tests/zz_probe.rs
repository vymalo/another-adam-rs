//! Temporary: what this macOS does, printed. Removed before the merge.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used)]
use std::process::Command;

#[test]
fn what_this_macos_does() {
    let dir = tempfile::tempdir().unwrap();
    let mut other = Command::new("/bin/sleep")
        .arg("120")
        .env_clear()
        .env("SECRET", "LEAKED")
        .spawn()
        .unwrap();
    std::fs::write(dir.path().join("a.py"),
        "import ctypes, sys\nc = ctypes.CDLL(None, use_errno=True)\nb = ctypes.create_string_buffer(262144)\n\
         def t(label, *m):\n    mib = (ctypes.c_int * len(m))(*m); n = ctypes.c_size_t(len(b))\n    r = c.sysctl(mib, len(m), b, ctypes.byref(n), None, ctypes.c_size_t(0))\n    print(label, r, ctypes.get_errno(), b'LEAKED' in b.raw[:n.value] if r == 0 else '')\n\
         p = int(sys.argv[1])\nt('procargs2', 1, 49, p)\nt('procargs', 1, 38, p)\nt('proc.pid', 1, 14, 1, p)\nt('proc.all', 1, 14, 0)\nt('bootargs-osversion', 1, 65)\n").unwrap();
    let pid = other.id().to_string();
    let mut said = String::new();
    let py = String::from_utf8(
        Command::new("/usr/bin/xcrun")
            .args(["-f", "python3"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    for profile in [
        "(allow default)",
        "(allow default)(deny sysctl-read)",
        "(allow default)(deny sysctl*)",
        "(allow default)(deny sysctl-read (sysctl-name \"kern.procargs2\"))",
        "(allow default)(deny sysctl-read (sysctl-name-prefix \"kern.proc\"))",
        "(allow default)(deny process-info*)",
        "(deny default)(allow process-exec)(allow process-fork)(allow file-read*)(allow file-map-executable)",
        "(deny default)(allow process-exec)(allow process-fork)(allow file-read*)(allow file-map-executable)(allow process-info* (target same-sandbox))",
        "(deny default)(allow process-exec)(allow process-fork)(allow file-read*)(allow file-map-executable)(allow process-info* (target self))",
        "(deny default)(allow process-exec)(allow process-fork)(allow file-read*)(allow file-map-executable)(allow sysctl-read (sysctl-name-prefix \"sysctl.\"))",
        "(deny default)(allow process-exec)(allow process-fork)(allow file-read*)(allow file-map-executable)(allow sysctl-read (sysctl-name-prefix \"kern.os\"))",
        "(deny default)(allow process-exec)(allow process-fork)(allow file-read*)(allow file-map-executable)(allow sysctl-read)(deny sysctl-read (sysctl-name-prefix \"kern.proc\"))",
        "(allow default)(deny process-info*)(allow process-info* (target self))",
        "(allow default)(deny process-info*)(deny sysctl*)(allow sysctl-read (sysctl-name-prefix \"hw.\"))",
    ] {
        let out = Command::new("/usr/bin/sandbox-exec")
            .args([
                "-p",
                &format!("(version 1){profile}"),
                py.trim(),
                "a.py",
                &pid,
            ])
            .current_dir(dir.path())
            .output()
            .unwrap();
        said += &format!(
            "## {profile}\n{}{}\n",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    for script in [
        "getconf DARWIN_USER_TEMP_DIR; ls -la $(getconf DARWIN_USER_TEMP_DIR) | head -20",
        "export DIRHELPER_USER_DIR_SUFFIX=adam-probe; getconf DARWIN_USER_TEMP_DIR; getconf DARWIN_USER_CACHE_DIR; TMPDIR=/nowhere mktemp; TMPDIR=/nowhere mktemp -d; cc --version 2>&1 | head -2; ls -la $(getconf DARWIN_USER_TEMP_DIR)",
        "man mktemp | col -b | sed -n 1,60p; sw_vers; xcode-select -p; man sandbox-exec | col -b | head -40",
        "sandbox-exec -p '(version 1)(allow default)' sandbox-exec -p '(version 1)(allow default)' echo nested-ok",
        "cp /usr/bin/true ./t && echo; strings /usr/lib/libSystem.B.dylib 2>/dev/null | grep -i dirhelper",
    ] {
        let out = Command::new("/bin/bash")
            .args(["-c", script])
            .current_dir(dir.path())
            .output()
            .unwrap();
        said += &format!(
            "## {script}\n{}{}\n",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    other.kill().unwrap();
    other.wait().unwrap();
    panic!("{said}");
}
