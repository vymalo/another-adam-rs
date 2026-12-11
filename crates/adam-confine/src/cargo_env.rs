//! What a person's cargo configuration would break in the sandbox, and the environment that mends it
//! (ADR 0116): the person changes nothing.
//!
//! `~/.cargo/config.toml` is read-only in the sandbox (it is a toolchain file), and cargo reads it. A
//! `build.build-dir` or `build.target-dir` that points outside the project (another drive, a shared
//! cache, `{workspace-path-hash}` under a folder of the home) names a place the sandbox does not let a
//! command write, so `cargo build` stops at `target/CACHEDIR.TAG`. A `build.rustc-wrapper` of `sccache`
//! needs a cache folder and a unix socket the sandbox refuses; a linker at a path the sandbox hides is
//! not found; and with the network off a crate that is not in the cache cannot be fetched.
//!
//! The environment wins over the configuration in cargo, so the sandbox sets, **for the command only**:
//!
//! * `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR`, inside the project, **only when the configuration
//!   that applies points outside it**. The configuration that applies is cargo's own order: the
//!   project's `.cargo/config.toml` files, nearest first, then the person's. A project's own file that
//!   points inside the project still wins.
//! * `RUSTC_WRAPPER` and `RUSTC_WORKSPACE_WRAPPER` empty, when the configuration names `sccache`.
//! * `CARGO_TARGET_<TRIPLE>_LINKER=cc`, when a `[target.<triple>]` names a linker path the sandbox
//!   hides.
//! * `CARGO_NET_OFFLINE=true`, while the network is off: cargo then says at once that it is offline,
//!   instead of retrying a download that cannot happen.
//!
//! A variable the host set on the command itself is never replaced. Nothing here lets a command write
//! anywhere new: the target folder is the project's own, which is writable already.
//!
//! Not covered (cargo's own message tells the model): `include = [...]` files, `[source]` replacements
//! that name a hidden folder, `http.cainfo` at a hidden path with the network on, and `cfg(...)` tables.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// A configuration file and what it says.
pub(crate) struct ConfigFile {
    path: PathBuf,
    table: toml::Table,
}

impl ConfigFile {
    pub(crate) fn parse(path: PathBuf, text: &str) -> Option<Self> {
        Some(Self {
            path,
            table: text.parse().ok()?,
        })
    }
}

/// The configuration files that apply to a command run in `cwd`, nearest first: the `.cargo/config.toml`
/// (or `config`) of `cwd` and each folder above it **up to and including** `work`, then the person's, in
/// `home/.cargo`. Unreadable or invalid files are left out: cargo says what is wrong with them. A link is **not
/// followed** for the project's files (the model writes them), and **is** for the person's: a dotfile manager keeps
/// `~/.cargo/config.toml` as a link to a file elsewhere, and the person's files are the person's.
pub(crate) fn config_files(work: &Path, cwd: &Path, home: Option<&Path>) -> Vec<ConfigFile> {
    let mut folders: Vec<(PathBuf, bool)> = Vec::new();
    for dir in cwd.ancestors() {
        if !dir.starts_with(work) {
            break;
        }
        folders.push((dir.to_path_buf(), false));
    }
    if let Some(home) = home {
        folders.push((home.to_path_buf(), true));
    }
    let mut files = Vec::new();
    for (dir, follow) in folders {
        for name in ["config.toml", "config"] {
            let path = dir.join(".cargo").join(name);
            if let Some(text) = read_config(&path, follow) {
                if let Some(file) = ConfigFile::parse(path, &text) {
                    files.push(file);
                }
                // `config.toml` wins over `config` in the same folder.
                break;
            }
        }
    }
    files
}

/// The most a configuration file may be: cargo's own are a few lines.
const MAX_CONFIG: u64 = 1 << 20;

/// A configuration file's text, or `None` when it is not a plain, small, readable file. **This runs in the host,
/// outside the sandbox, on a path a command may have written** (the project's `.cargo/config.toml` is the model's to
/// write): a link to `/dev/zero` would be read until memory ran out, a FIFO would hang the read. So the file is opened
/// without following a link at the last step (`O_NOFOLLOW`) and without blocking (`O_NONBLOCK`, which lets a FIFO
/// open at once), it is checked **on the opened handle** to be a regular file, and at most [`MAX_CONFIG`] bytes of it
/// are read. Anything else is ignored: cargo, in the sandbox, says what is wrong with it.
///
/// `follow` lets a link at the last step be followed (`true` only for the person's own file, which the model cannot
/// write): what it leads to is held to the same rules, so a link to `/dev/zero` or to a FIFO is still ignored.
fn read_config(path: &Path, follow: bool) -> Option<String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let flags = if follow {
        libc::O_NONBLOCK
    } else {
        libc::O_NOFOLLOW | libc::O_NONBLOCK
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG {
        return None;
    }
    let mut text = String::new();
    // A file that grew while it was read is cut too.
    file.take(MAX_CONFIG + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_CONFIG).then_some(text)
}

/// What the plan needs to know of the sandbox.
pub(crate) struct Setting<'a> {
    /// The project folder, canonical.
    pub(crate) work: &'a Path,
    /// The person's home folder, when there is one.
    pub(crate) home: Option<&'a Path>,
    /// Folders a command can read (the system's, the toolchains', the project's).
    pub(crate) readable: &'a [PathBuf],
    /// Whether the network is off for this command.
    pub(crate) network_off: bool,
    /// The variables the host set on the command itself, which are never replaced.
    pub(crate) explicit: &'a BTreeMap<OsString, Option<OsString>>,
}

/// The first file that defines `path` (`["build", "target-dir"]`), with its value.
fn find<'a>(files: &'a [ConfigFile], path: &[&str]) -> Option<(&'a Path, &'a toml::Value)> {
    files.iter().find_map(|file| {
        let mut value: Option<&toml::Value> = None;
        let mut table = &file.table;
        for (i, key) in path.iter().enumerate() {
            let next = table.get(*key)?;
            if i + 1 == path.len() {
                value = Some(next);
            } else {
                table = next.as_table()?;
            }
        }
        value.map(|v| (file.path.as_path(), v))
    })
}

/// A path as written in a configuration file, resolved: relative to the folder that holds `.cargo`, the
/// templates cargo knows filled in (`{workspace-root}`, `{cargo-cache-home}`, `{workspace-path-hash}`).
/// `None` for a template it does not know.
fn resolve(text: &str, file: &Path, setting: &Setting<'_>) -> Option<PathBuf> {
    let mut text = text.replace("{workspace-root}", &setting.work.to_string_lossy());
    if text.contains("{cargo-cache-home}") {
        let home = setting.home?.join(".cargo");
        text = text.replace("{cargo-cache-home}", &home.to_string_lossy());
    }
    text = text.replace("{workspace-path-hash}", "hash");
    if text.contains('{') {
        return None;
    }
    let path = PathBuf::from(&text);
    let path = if path.is_absolute() {
        path
    } else {
        file.parent()?.parent()?.join(path)
    };
    Some(normal(&path))
}

/// `path` without `.` and `..` (no file is looked at).
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_set(setting: &Setting<'_>, name: &str) -> bool {
    setting.explicit.contains_key(&OsString::from(name))
}

/// The environment to give a command run in the project, from the configuration files that apply.
pub(crate) fn overrides(
    files: &[ConfigFile],
    setting: &Setting<'_>,
) -> BTreeMap<OsString, OsString> {
    let mut env: BTreeMap<OsString, OsString> = BTreeMap::new();
    let mut put = |name: &str, value: OsString| {
        if !is_set(setting, name) {
            env.insert(name.into(), value);
        }
    };
    // Where the target folder is: the project's default unless a file that points inside says otherwise.
    let mut target = setting.work.join("target");
    if let Some((file, value)) = find(files, &["build", "target-dir"])
        && let Some(text) = value.as_str()
    {
        match resolve(text, file, setting) {
            Some(path) if path.starts_with(setting.work) => target = path,
            _ => put("CARGO_TARGET_DIR", setting.work.join("target").into()),
        }
    }
    if let Some((file, value)) = find(files, &["build", "build-dir"])
        && let Some(text) = value.as_str()
        && !matches!(resolve(text, file, setting), Some(path) if path.starts_with(setting.work))
    {
        put("CARGO_BUILD_BUILD_DIR", target.join("build").into());
    }
    for (key, variable) in [
        ("rustc-wrapper", "RUSTC_WRAPPER"),
        ("rustc-workspace-wrapper", "RUSTC_WORKSPACE_WRAPPER"),
    ] {
        if let Some((_, value)) = find(files, &["build", key])
            && let Some(program) = value
                .as_str()
                .or_else(|| value.as_array()?.first()?.as_str())
            && is_cache_wrapper(program)
        {
            put(variable, OsString::new());
        }
    }
    for file in files {
        let Some(targets) = file.table.get("target").and_then(toml::Value::as_table) else {
            continue;
        };
        for (triple, table) in targets {
            if triple.starts_with("cfg(") {
                continue;
            }
            let Some(linker) = table.get("linker").and_then(toml::Value::as_str) else {
                continue;
            };
            // The nearest file that names this triple's linker decides: a later one is overridden by it.
            if find(files, &["target", triple, "linker"]).map(|(f, _)| f)
                != Some(file.path.as_path())
            {
                continue;
            }
            if hidden_program(linker, &file.path, setting) {
                let name = format!(
                    "CARGO_TARGET_{}_LINKER",
                    triple.to_uppercase().replace(['-', '.'], "_")
                );
                put(&name, "cc".into());
            }
        }
    }
    if setting.network_off {
        put("CARGO_NET_OFFLINE", "true".into());
    }
    env
}

/// A compiler cache that needs a folder to write and a socket to listen on, which the sandbox does not
/// give.
fn is_cache_wrapper(program: &str) -> bool {
    let name = Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program);
    matches!(name, "sccache" | "cachepot")
}

/// Whether a program named in the configuration is somewhere the sandbox hides: a path (not a bare name,
/// which is looked up on the sandbox's own `PATH`) outside every folder a command can read.
fn hidden_program(program: &str, file: &Path, setting: &Setting<'_>) -> bool {
    if !program.contains('/') {
        return false;
    }
    let Some(path) = resolve(program, file, setting) else {
        return true;
    };
    !(path.starts_with(setting.work) || setting.readable.iter().any(|r| path.starts_with(r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `f` on a thread and gives its answer, or fails if it has not finished in ten seconds (a read that blocks).
    fn within_ten_seconds<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let handle = std::thread::spawn(f);
        for _ in 0..200 {
            if handle.is_finished() {
                return handle.join().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the read blocked");
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    const WORK: &str = "/w/project";
    const HOME: &str = "/h/ann";

    fn files(person: &str, project: Option<&str>) -> Vec<ConfigFile> {
        let mut all = Vec::new();
        if let Some(text) = project {
            all.extend(ConfigFile::parse(
                format!("{WORK}/.cargo/config.toml").into(),
                text,
            ));
        }
        all.extend(ConfigFile::parse(
            format!("{HOME}/.cargo/config.toml").into(),
            person,
        ));
        all
    }

    fn plan(
        files: &[ConfigFile],
        network_off: bool,
        explicit: &[(&str, &str)],
    ) -> BTreeMap<String, String> {
        let explicit: BTreeMap<OsString, Option<OsString>> = explicit
            .iter()
            .map(|(k, v)| ((*k).into(), Some((*v).into())))
            .collect();
        let readable = [
            PathBuf::from("/usr"),
            PathBuf::from(format!("{HOME}/.cargo/bin")),
        ];
        let setting = Setting {
            work: Path::new(WORK),
            home: Some(Path::new(HOME)),
            readable: &readable,
            network_off,
            explicit: &explicit,
        };
        overrides(files, &setting)
            .into_iter()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn a_build_dir_outside_the_project_is_put_inside_it() {
        let f = files(
            "[build]\nbuild-dir = \"/other/drive/{workspace-path-hash}\"\n",
            None,
        );
        let got = plan(&f, false, &[]);
        assert_eq!(
            got.get("CARGO_BUILD_BUILD_DIR").map(String::as_str),
            Some("/w/project/target/build")
        );
        assert!(
            !got.contains_key("CARGO_TARGET_DIR"),
            "the target folder was not moved: {got:?}"
        );
    }

    #[test]
    fn a_target_dir_outside_moves_both() {
        let f = files(
            "[build]\ntarget-dir = \"/other/t\"\nbuild-dir = \"/other/b\"\n",
            None,
        );
        let got = plan(&f, false, &[]);
        assert_eq!(
            got.get("CARGO_TARGET_DIR").map(String::as_str),
            Some("/w/project/target")
        );
        assert_eq!(
            got.get("CARGO_BUILD_BUILD_DIR").map(String::as_str),
            Some("/w/project/target/build")
        );
    }

    #[test]
    fn a_relative_path_is_the_homes_and_so_outside() {
        // Relative to the folder that holds `.cargo`: `/h/ann/cache`.
        let f = files("[build]\nbuild-dir = \"cache\"\n", None);
        assert!(plan(&f, false, &[]).contains_key("CARGO_BUILD_BUILD_DIR"));
        let f = files("[build]\nbuild-dir = \"{cargo-cache-home}/b\"\n", None);
        assert!(plan(&f, false, &[]).contains_key("CARGO_BUILD_BUILD_DIR"));
    }

    #[test]
    fn a_path_inside_the_project_is_left_alone() {
        let f = files(
            "[build]\nbuild-dir = \"{workspace-root}/out/{workspace-path-hash}\"\ntarget-dir = \"/w/project/t\"\n",
            None,
        );
        assert!(plan(&f, false, &[]).is_empty());
        let f = files("[build]\nbuild-dir = \"/w/project/../project/b\"\n", None);
        assert!(plan(&f, false, &[]).is_empty());
        // A `..` that leaves the project is outside.
        let f = files("[build]\nbuild-dir = \"/w/project/../elsewhere\"\n", None);
        assert!(plan(&f, false, &[]).contains_key("CARGO_BUILD_BUILD_DIR"));
    }

    #[test]
    fn the_projects_own_file_wins_where_it_points_inside() {
        let f = files(
            "[build]\ntarget-dir = \"/other/t\"\nbuild-dir = \"/other/b\"\n",
            Some("[build]\ntarget-dir = \"out\"\nbuild-dir = \"out/b\"\n"),
        );
        // Both are the project's own and inside it: nothing is overridden.
        assert!(
            plan(&f, false, &[]).is_empty(),
            "{:?}",
            plan(&f, false, &[])
        );
        // The project's target folder is where the build folder goes when only that one is outside.
        let f = files(
            "[build]\nbuild-dir = \"/other/b\"\n",
            Some("[build]\ntarget-dir = \"out\"\n"),
        );
        assert_eq!(
            plan(&f, false, &[])
                .get("CARGO_BUILD_BUILD_DIR")
                .map(String::as_str),
            Some("/w/project/out/build")
        );
        // A project file that points outside is overridden like the person's.
        let f = files("", Some("[build]\ntarget-dir = \"/other/x\"\n"));
        assert!(plan(&f, false, &[]).contains_key("CARGO_TARGET_DIR"));
    }

    #[test]
    fn what_the_host_set_is_never_replaced() {
        let f = files(
            "[build]\ntarget-dir = \"/other/t\"\nbuild-dir = \"/other/b\"\n",
            None,
        );
        let got = plan(
            &f,
            true,
            &[
                ("CARGO_TARGET_DIR", "/anywhere"),
                ("CARGO_NET_OFFLINE", "false"),
            ],
        );
        assert!(!got.contains_key("CARGO_TARGET_DIR"));
        assert!(!got.contains_key("CARGO_NET_OFFLINE"));
        assert!(got.contains_key("CARGO_BUILD_BUILD_DIR"));
    }

    #[test]
    fn a_compiler_cache_is_switched_off_and_another_wrapper_is_left() {
        let f = files("[build]\nrustc-wrapper = \"sccache\"\n", None);
        assert_eq!(
            plan(&f, false, &[])
                .get("RUSTC_WRAPPER")
                .map(String::as_str),
            Some("")
        );
        let f = files(
            "[build]\nrustc-workspace-wrapper = \"/h/ann/.cargo/bin/sccache\"\n",
            None,
        );
        assert_eq!(
            plan(&f, false, &[])
                .get("RUSTC_WORKSPACE_WRAPPER")
                .map(String::as_str),
            Some("")
        );
        let f = files("[build]\nrustc-wrapper = \"my-wrapper\"\n", None);
        assert!(plan(&f, false, &[]).is_empty());
    }

    #[test]
    fn a_linker_the_sandbox_hides_is_replaced_and_one_it_shows_is_left() {
        let f = files(
            "[target.x86_64-unknown-linux-gnu]\nlinker = \"/mnt/tools/bin/ld-fancy\"\n[target.aarch64-unknown-linux-gnu]\nlinker = \"/h/ann/.cargo/bin/mold\"\n[target.'cfg(unix)']\nlinker = \"/mnt/x\"\n[target.wasm32-unknown-unknown]\nlinker = \"wasm-ld\"\n",
            None,
        );
        let got = plan(&f, false, &[]);
        assert_eq!(
            got.get("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER")
                .map(String::as_str),
            Some("cc")
        );
        assert_eq!(got.len(), 1, "{got:?}");
    }

    #[test]
    fn the_network_off_makes_cargo_offline_and_on_does_not() {
        let f = files("", None);
        assert_eq!(
            plan(&f, true, &[])
                .get("CARGO_NET_OFFLINE")
                .map(String::as_str),
            Some("true")
        );
        assert!(plan(&f, false, &[]).is_empty());
    }

    #[test]
    fn a_plain_small_file_is_read_and_a_link_a_fifo_and_a_huge_file_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.toml");
        write(&real, "[build]\nbuild-dir = \"/other\"\n");
        assert!(
            read_config(&real, false).is_some(),
            "the control: a plain file is read"
        );
        // A link, even to a valid file, is not followed at the last step (a link to `/dev/zero` would never end).
        let link = dir.path().join("link.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(read_config(&link, false).is_none(), "a link is ignored");
        // A FIFO opens at once and is not a regular file: it is neither read nor waited for. A thread says if it hangs.
        let fifo = dir.path().join("fifo.toml");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let path = fifo.clone();
        let got = within_ten_seconds(move || read_config(&path, false));
        assert!(got.is_none(), "a FIFO is ignored");
        // Too large: valid, and ignored.
        let big = dir.path().join("big.toml");
        write(&big, &format!("#{}\n", "x".repeat(2 * 1024 * 1024)));
        assert!(
            read_config(&big, false).is_none(),
            "more than a megabyte is ignored"
        );
        // A folder named like a file.
        let folder = dir.path().join("dir.toml");
        std::fs::create_dir(&folder).unwrap();
        assert!(read_config(&folder, false).is_none());
    }

    #[test]
    fn the_persons_own_config_may_be_a_link_and_what_it_leads_to_is_held_to_the_same_rules() {
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("home");
        write(
            &base.path().join("dotfiles/cargo-config.toml"),
            "[build]\nbuild-dir = \"/other\"\n",
        );
        std::fs::create_dir_all(home.join(".cargo")).unwrap();
        std::os::unix::fs::symlink(
            base.path().join("dotfiles/cargo-config.toml"),
            home.join(".cargo/config.toml"),
        )
        .unwrap();
        let work = base.path().join("w");
        std::fs::create_dir_all(&work).unwrap();
        let got = config_files(&work, &work, Some(&home));
        assert_eq!(got.len(), 1, "the person's link is followed");
        // A link to a device or a FIFO is still ignored, and nothing blocks.
        std::fs::remove_file(home.join(".cargo/config.toml")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", home.join(".cargo/config.toml")).unwrap();
        let (w, h) = (work.clone(), home.clone());
        assert_eq!(
            within_ten_seconds(move || config_files(&w, &w, Some(&h)).len()),
            0
        );
        std::fs::remove_file(home.join(".cargo/config.toml")).unwrap();
        let fifo = base.path().join("fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        std::os::unix::fs::symlink(&fifo, home.join(".cargo/config.toml")).unwrap();
        let (w, h) = (work.clone(), home.clone());
        assert_eq!(
            within_ten_seconds(move || config_files(&w, &w, Some(&h)).len()),
            0
        );
        // A link in the project is still not followed.
        write(&work.join("real"), "[build]\ntarget-dir = \"/other\"\n");
        std::fs::create_dir_all(work.join(".cargo")).unwrap();
        std::os::unix::fs::symlink(work.join("real"), work.join(".cargo/config.toml")).unwrap();
        assert!(config_files(&work, &work, None).is_empty());
    }

    #[test]
    fn a_project_config_that_is_a_link_or_a_fifo_gives_no_override_and_no_hang() {
        let base = tempfile::tempdir().unwrap();
        let work = base.path().join("w");
        write(&work.join("real"), "[build]\ntarget-dir = \"/other\"\n");
        std::fs::create_dir_all(work.join(".cargo")).unwrap();
        std::os::unix::fs::symlink(work.join("real"), work.join(".cargo/config.toml")).unwrap();
        assert!(config_files(&work, &work, None).is_empty());
        std::fs::remove_file(work.join(".cargo/config.toml")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(work.join(".cargo/config.toml"))
                .status()
                .unwrap()
                .success()
        );
        let (w, c) = (work.clone(), work.clone());
        assert_eq!(
            within_ten_seconds(move || config_files(&w, &c, None).len()),
            0
        );
    }

    #[test]
    fn a_file_cargo_cannot_read_is_left_to_cargo() {
        assert!(ConfigFile::parse("/x/.cargo/config.toml".into(), "[build\nbad").is_none());
        let f = files("[build]\nbuild-dir = 5\n", None);
        assert!(plan(&f, false, &[]).is_empty());
    }
}
