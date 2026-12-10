//! The helper a sandboxed command is started through: it restricts itself (Landlock, seccomp, no new
//! privileges, closed descriptors) and then replaces itself with the command. See
//! `adam_confine::helper`.

#[cfg(target_os = "linux")]
fn main() {
    adam_confine::helper::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("adam-sandbox-exec: Linux only");
    std::process::exit(125);
}
