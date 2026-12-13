//! Repository references and the on-disk layout derived from them.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{WorkspaceError, WorkspaceResult};
use crate::person::{MirrorScope, PersonLabel};

/// A repository to work on and the branch new work is based on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    /// `https://github.com/owner/repo(.git)`, or (for tests and local
    /// mirrors) an absolute filesystem path / `file://` URL.
    ///
    /// The URL must not embed credentials; they are rejected.
    pub url: String,
    /// Branch new worktrees start from (`origin/<base_branch>`) and pull
    /// requests target.
    pub base_branch: String,
}

impl RepoRef {
    /// Build a reference.
    pub fn new(url: impl Into<String>, base_branch: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            base_branch: base_branch.into(),
        }
    }

    /// Parse [`RepoRef::url`] into host, owner and name.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for unsupported schemes, embedded
    /// credentials, relative paths, or URLs that are not `host/owner/repo`.
    pub fn locate(&self) -> WorkspaceResult<RepoLocation> {
        RepoLocation::parse(&self.url)
    }
}

/// Where a repository lives, in the form the mirror layout needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoLocation {
    /// Lowercased host (with `:port` as `_port`), or `local` for filesystem
    /// remotes.
    pub host: String,
    /// Owner or organisation. For filesystem remotes, a stable hash of the
    /// path (so two different `.../remote.git` never share a mirror).
    pub owner: String,
    /// Repository name without the `.git` suffix.
    pub name: String,
    remote: Remote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Remote {
    /// `http(s)://host[:port]/`; the scope for the auth header.
    Http {
        scope: String,
        /// Lowercased host name as parsed by the URL parser.
        hostname: String,
        port: Option<u16>,
        secure: bool,
        /// `<scope><owner>/<name>.git`, rebuilt from the parsed parts.
        canonical: String,
    },
    Local,
}

/// Whether the text has an `@` in its authority. An empty user part
/// (`https://@host/o/r`) parses as no credentials and is refused all the same.
fn authority_has_at(raw: &str) -> bool {
    raw.split_once("://")
        .map(|(_, rest)| rest.split(['/', '\\', '?', '#']).next().unwrap_or(""))
        .is_some_and(|authority| authority.contains('@'))
}

/// Whether `Url::to_file_path` can turn this `file` URL into an absolute path. It must be asked
/// before the call, because `url` 2.5.9 `debug_assert!`s that the path it built is absolute and
/// panics when it is not (`file://A:?` is the path `/A:`, a drive with nothing after it, which on
/// Windows is `A:` and relative to the drive's current directory). A drive needs a segment after
/// it (`file:///A:/` is `A:\`). Unix paths from a URL always start at the root, so the shape is
/// only refused on Windows.
fn file_url_has_an_absolute_path(url: &Url) -> bool {
    if !cfg!(windows) {
        return true;
    }
    drive_has_a_segment_after_it(url.path())
}

/// The Windows rule of [`file_url_has_an_absolute_path`], on the URL's path (`/A:/x`), whatever
/// the platform, so it is tested everywhere.
fn drive_has_a_segment_after_it(path: &str) -> bool {
    path.strip_prefix('/').unwrap_or(path).contains('/')
}

impl RepoLocation {
    fn parse(raw: &str) -> WorkspaceResult<Self> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(invalid("repository url is empty"));
        }
        if !raw.contains("://") {
            return Self::local(Path::new(raw));
        }
        let url = Url::parse(raw).map_err(|e| invalid(format!("bad repository url: {e}")))?;
        match url.scheme() {
            "http" | "https" => {
                if !url.username().is_empty() || url.password().is_some() || authority_has_at(raw) {
                    return Err(invalid(
                        "repository urls must not embed credentials; pass them through GitCredentials",
                    ));
                }
                if url.query().is_some() || url.fragment().is_some() {
                    return Err(invalid("repository url must not have a query or fragment"));
                }
                let host = url
                    .host_str()
                    .ok_or_else(|| invalid("repository url has no host"))?
                    .to_ascii_lowercase();
                let segments: Vec<&str> = url
                    .path_segments()
                    .map(|s| s.filter(|p| !p.is_empty()).collect())
                    .unwrap_or_default();
                let [owner, name] = segments[..] else {
                    return Err(invalid(format!(
                        "expected {}://{host}/<owner>/<repo>, got path {:?}",
                        url.scheme(),
                        url.path()
                    )));
                };
                let name = name.strip_suffix(".git").unwrap_or(name);
                let (host_dir, scope) = match url.port() {
                    Some(port) => (
                        format!("{host}_{port}"),
                        format!("{}://{host}:{port}/", url.scheme()),
                    ),
                    None => (host.clone(), format!("{}://{host}/", url.scheme())),
                };
                // A host directory shaped like a person's label would be read as one by the sweep.
                if PersonLabel::parse_dir(&host_dir).is_some() {
                    return Err(invalid(
                        "repository host is named like a person's mirror directory",
                    ));
                }
                let owner = path_component(owner)?;
                let name = path_component(name)?;
                let canonical = format!("{scope}{owner}/{name}.git");
                Ok(Self {
                    host: path_component(&host_dir)?,
                    owner,
                    name,
                    remote: Remote::Http {
                        scope,
                        hostname: host,
                        port: url.port(),
                        secure: url.scheme() == "https",
                        canonical,
                    },
                })
            }
            "file" => {
                // A host other than `localhost` is a share (`file://server/share`) on Windows, and no local path. Only a local
                // path is a repository: the check is before `to_file_path`, which panics on some hosts there.
                if !matches!(url.host_str(), None | Some("" | "localhost")) {
                    return Err(invalid("file url is not a local path"));
                }
                if !file_url_has_an_absolute_path(&url) {
                    return Err(invalid("file url is not a local path"));
                }
                let path = url
                    .to_file_path()
                    .map_err(|()| invalid("file url is not a local path"))?;
                Self::local(&path)
            }
            other => Err(invalid(format!(
                "unsupported repository scheme {other:?} (use https or a local path)"
            ))),
        }
    }

    fn local(path: &Path) -> WorkspaceResult<Self> {
        if !path.is_absolute() {
            return Err(invalid(format!(
                "repository {path:?} is neither a URL nor an absolute path"
            )));
        }
        let text = path.to_string_lossy();
        let text = text.trim_end_matches('/');
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| invalid("repository path has no final component"))?;
        let name = file.strip_suffix(".git").unwrap_or(&file);
        Ok(Self {
            host: "local".to_owned(),
            owner: format!("{:016x}", fnv1a(text.as_bytes())),
            name: lossy_component(name),
            remote: Remote::Local,
        })
    }

    /// `git/<host>/<owner>/<name>.git`, relative to the workspace root.
    pub fn mirror_relative(&self) -> PathBuf {
        PathBuf::from("git")
            .join(&self.host)
            .join(&self.owner)
            .join(format!("{}.git", self.name))
    }

    /// The mirror's path in `scope`, relative to the workspace root: `git/<host>/<owner>/<name>.git`
    /// for [`MirrorScope::Shared`], `git/p-<label>/<host>/<owner>/<name>.git` for a person.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::NoPerson`] for [`MirrorScope::NoPerson`]: there is no path to fall back to.
    pub fn mirror_relative_in(&self, scope: &MirrorScope) -> WorkspaceResult<PathBuf> {
        let mut path = PathBuf::from("git");
        if let Some(person) = scope.dir()? {
            path.push(person);
        }
        Ok(path
            .join(&self.host)
            .join(&self.owner)
            .join(format!("{}.git", self.name)))
    }

    /// Whether the remote is a filesystem path rather than an http(s) server.
    pub fn is_local(&self) -> bool {
        self.remote == Remote::Local
    }

    /// `scheme://host[:port]/`, the scope credentials are limited to, for
    /// http(s) remotes.
    pub(crate) fn http_scope(&self) -> Option<&str> {
        match &self.remote {
            Remote::Http { scope, .. } => Some(scope),
            Remote::Local => None,
        }
    }

    /// The URL git is given for an http(s) remote: rebuilt from the parsed
    /// parts (`scheme://host[:port]/owner/name.git`), never the caller's raw
    /// string, so what git connects to is exactly what was checked against the
    /// host allowlist (no parser differential).
    pub(crate) fn canonical_http_url(&self) -> Option<&str> {
        match &self.remote {
            Remote::Http { canonical, .. } => Some(canonical),
            Remote::Local => None,
        }
    }

    /// What git is told to connect to: the canonical URL of an http(s) remote, else `raw` (a
    /// filesystem path or `file://` URL). Authenticated commands name **this** and not the remote
    /// called `origin`, so a `remote.origin.url` or `pushurl` that someone changed in the shared
    /// mirror's config cannot redirect what carries the credentials.
    pub(crate) fn remote_url<'a>(&'a self, raw: &'a str) -> &'a str {
        self.canonical_http_url().unwrap_or(raw)
    }

    /// Whether an http(s) remote is reached over TLS.
    pub(crate) fn is_secure(&self) -> bool {
        matches!(&self.remote, Remote::Http { secure: true, .. })
    }

    /// Whether `entry` (`host` for any port, or `host:port`, case-insensitive)
    /// names this remote's server. Filesystem remotes never match.
    pub(crate) fn matches_host(&self, entry: &str) -> bool {
        let Remote::Http { hostname, port, .. } = &self.remote else {
            return false;
        };
        let entry = entry.trim().to_ascii_lowercase();
        if entry == *hostname {
            return true;
        }
        matches!(port, Some(p) if entry == format!("{hostname}:{p}"))
    }
}

fn invalid(message: impl Into<String>) -> WorkspaceError {
    WorkspaceError::Invalid(message.into())
}

/// A path component that is safe to use as a directory name.
fn path_component(part: &str) -> WorkspaceResult<String> {
    let ok = !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if ok {
        Ok(part.to_owned())
    } else {
        Err(invalid(format!(
            "repository url component {part:?} has characters outside [A-Za-z0-9._-]"
        )))
    }
}

fn lossy_component(part: &str) -> String {
    let s: String = part
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s == "." || s == ".." {
        "repo".to_owned()
    } else {
        s
    }
}

/// FNV-1a, 64 bit. Stable across Rust versions (unlike `DefaultHasher`), which
/// matters because the result names directories that outlive the process.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(url: &str) -> WorkspaceResult<RepoLocation> {
        RepoRef::new(url, "main").locate()
    }

    /// Found by `prop_parse_accepts_only_safe_locations` on `windows-latest` (2026-12-13): `url`
    /// 2.5.9 panics in `to_file_path` for it, so it must be refused before the call.
    #[test]
    fn a_file_url_that_is_only_a_drive_is_refused_and_does_not_panic() {
        assert!(!drive_has_a_segment_after_it("/A:"));
        assert!(!drive_has_a_segment_after_it("/a%3A"));
        assert!(drive_has_a_segment_after_it("/A:/"));
        assert!(drive_has_a_segment_after_it("/A:/work/repo.git"));
        let url = Url::parse("file://A:?").unwrap();
        assert_eq!(
            url.path(),
            "/A:",
            "the URL parser gives the path of the input"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_file_url_of_a_drive_and_a_path_is_still_a_repository() {
        assert!(loc("file:///C:/work/repo.git").is_ok());
        assert!(matches!(loc("file://A:?"), Err(WorkspaceError::Invalid(_))));
        assert!(loc("file://A:").is_err());
    }

    #[test]
    fn parses_github_urls() {
        for url in [
            "https://github.com/vymalo/adam.git",
            "https://GitHub.com/vymalo/adam",
            "https://github.com/vymalo/adam/",
        ] {
            let l = loc(url).unwrap();
            assert_eq!(
                (l.host.as_str(), l.owner.as_str(), l.name.as_str()),
                ("github.com", "vymalo", "adam"),
                "{url}"
            );
            assert_eq!(
                l.mirror_relative(),
                PathBuf::from("git/github.com/vymalo/adam.git")
            );
            assert_eq!(l.http_scope(), Some("https://github.com/"));
            assert!(!l.is_local());
        }
    }

    #[test]
    fn keeps_the_port_out_of_the_host_dir_name() {
        let l = loc("http://127.0.0.1:8080/o/r.git").unwrap();
        assert_eq!(l.host, "127.0.0.1_8080");
        assert_eq!(l.http_scope(), Some("http://127.0.0.1:8080/"));
    }

    #[test]
    fn rejects_credentials_and_odd_urls() {
        for url in [
            "https://x-access-token:secret@github.com/o/r.git",
            "https://user@github.com/o/r.git",
            "https://@github.com/o/r.git",
            "https://:@github.com/o/r.git",
            "https://@a/a\\a",
            "https://github.com/o",
            "https://github.com/o/r/extra",
            "https://github.com/o/r?x=1",
            "ssh://git@github.com/o/r.git",
            "git@github.com:o/r.git",
            "relative/path",
            "",
        ] {
            assert!(
                matches!(loc(url), Err(WorkspaceError::Invalid(_))),
                "{url} should be rejected"
            );
        }
    }

    /// Absolute paths of a local remote, and the `file://` URL of the first, as the platform spells them.
    #[cfg(unix)]
    const A_REMOTE: &str = "/tmp/a/remote.git";
    #[cfg(unix)]
    const B_REMOTE: &str = "/tmp/b/remote.git";
    #[cfg(unix)]
    const A_REMOTE_URL: &str = "file:///tmp/a/remote.git";
    #[cfg(windows)]
    const A_REMOTE: &str = r"C:\tmp\a\remote.git";
    #[cfg(windows)]
    const B_REMOTE: &str = r"C:\tmp\b\remote.git";
    #[cfg(windows)]
    const A_REMOTE_URL: &str = "file:///C:/tmp/a/remote.git";

    #[test]
    fn host_entries_match_by_name_or_name_and_port() {
        let l = loc("https://GitHub.com/o/r.git").unwrap();
        assert!(l.matches_host("github.com"));
        assert!(l.matches_host(" GITHUB.com "));
        assert!(!l.matches_host("github.com:8443"));
        assert!(!l.matches_host("evil.com"));
        assert!(!l.matches_host("hub.com"));
        assert!(!l.matches_host("github.com.evil.com"));
        let p = loc("http://127.0.0.1:8080/o/r.git").unwrap();
        assert!(p.matches_host("127.0.0.1"));
        assert!(p.matches_host("127.0.0.1:8080"));
        assert!(!p.matches_host("127.0.0.1:8081"));
        assert!(!loc(A_REMOTE).unwrap().matches_host("local"));
    }

    #[test]
    fn git_is_given_the_rebuilt_url_not_the_raw_string() {
        let l = loc("https://GitHub.com/vymalo/adam/").unwrap();
        assert_eq!(
            l.canonical_http_url(),
            Some("https://github.com/vymalo/adam.git")
        );
        // A backslash is a path separator to the URL parser but not to every
        // other parser; such a URL must not survive parsing at all.
        assert!(loc("https://evil.com\\@github.com/o/r").is_err());
        assert!(loc("https://github.com/o/r.git").unwrap().is_secure());
        assert!(!loc("http://127.0.0.1:1/o/r").unwrap().is_secure());
    }

    #[test]
    fn local_paths_get_a_stable_distinct_owner() {
        let a = loc(A_REMOTE).unwrap();
        let b = loc(B_REMOTE).unwrap();
        let a2 = loc(A_REMOTE_URL).unwrap();
        assert_eq!(a.host, "local");
        assert_eq!(a.name, "remote");
        assert_ne!(a.owner, b.owner);
        assert_eq!(a.owner, a2.owner);
        assert!(a.is_local());
        assert_eq!(a.http_scope(), None);
    }

    mod prop {
        use proptest::prelude::*;

        use super::*;

        fn safe_component(part: &str) -> bool {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        }

        /// Whatever a location parsed from `raw` says, it is safe to use.
        fn assert_safe(loc: &RepoLocation) -> Result<(), TestCaseError> {
            prop_assert!(safe_component(&loc.host), "host {:?}", loc.host);
            prop_assert!(safe_component(&loc.owner), "owner {:?}", loc.owner);
            prop_assert!(safe_component(&loc.name), "name {:?}", loc.name);
            let rel = loc.mirror_relative();
            prop_assert!(rel.is_relative());
            prop_assert!(
                rel.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
                "{rel:?}"
            );
            Ok(())
        }

        proptest! {
            /// A URL that embeds credentials is refused, however they are
            /// spelled (user only, user and password, percent-escapes, `@`
            /// and `:` inside the password): the secret never reaches a
            /// location, a mirror path or a scope.
            #[test]
            fn prop_parse_never_keeps_userinfo(
                scheme in prop_oneof![Just("http"), Just("https")],
                user in "[A-Za-z0-9._~%-]{1,12}",
                password in proptest::option::of("[A-Za-z0-9._~%:@!$&'()*+,;=-]{1,16}"),
                owner in "[a-z][a-z0-9-]{0,10}",
                name in "[a-z][a-z0-9._-]{0,10}",
            ) {
                let userinfo = match &password {
                    Some(p) => format!("{user}:{p}"),
                    None => user.clone(),
                };
                let url = format!("{scheme}://{userinfo}@github.com/{owner}/{name}.git");
                let parsed = loc(&url);
                prop_assert!(
                    matches!(parsed, Err(WorkspaceError::Invalid(_))),
                    "{url} was accepted: {parsed:?}"
                );
            }

            /// Any string that parses yields a location that is path-safe and
            /// whose http scope carries no userinfo, whatever URL tricks the
            /// input plays (backslashes, `@`, encoded dots, odd ports).
            #[test]
            fn prop_parse_accepts_only_safe_locations(
                rest in "[a-zA-Z0-9/:@.%#?\\\\_~ -]{0,40}",
                scheme in prop_oneof![Just("https://"), Just("http://"), Just("file://"), Just("")],
            ) {
                let raw = format!("{scheme}{rest}");
                if let Ok(location) = loc(&raw) {
                    assert_safe(&location)?;
                    if let Some(scope) = location.http_scope() {
                        let url = Url::parse(scope).expect("the scope is a URL");
                        prop_assert!(url.username().is_empty() && url.password().is_none());
                        prop_assert_eq!(url.path(), "/");
                    }
                    // Nothing after the credentials-free URL leaks: the
                    // original text with an `@` before the path never parses.
                    if raw.starts_with("http") && !location.is_local() {
                        let after_scheme = raw.split("://").nth(1).unwrap_or("");
                        let authority = after_scheme.split(['/', '\\', '?', '#']).next().unwrap_or("");
                        prop_assert!(!authority.contains('@'), "{raw}");
                    }
                }
            }

            /// Absolute local paths are always accepted as distinct-per-path
            /// mirrors and stay inside the mirror tree.
            #[test]
            fn prop_local_paths_stay_inside_the_mirror_tree(
                segments in proptest::collection::vec("[ -~]{1,12}", 1..5),
            ) {
                let raw = format!("/{}", segments.join("/"));
                if let Ok(location) = loc(&raw) {
                    prop_assert!(location.is_local());
                    assert_safe(&location)?;
                }
            }
        }
    }
}
