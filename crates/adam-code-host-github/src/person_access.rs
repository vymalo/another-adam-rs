//! [`RepoAccess`] for GitHub: what the person's own token may do on a repository (ADR 0072).

use std::fmt;
use std::time::Duration;

use adam_person::{Need, RepoAccess, RepoAccessError};
use async_trait::async_trait;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;

const DEFAULT_API_BASE: &str = "https://api.github.com";
const API_VERSION: &str = "2022-11-28";
const AGENT: &str = concat!("adam-person-access/", env!("CARGO_PKG_VERSION"));
/// The most bytes read of the repository's answer.
const MAX_BODY_BYTES: usize = 256 * 1024;

/// Asks `GET /repos/{owner}/{name}` with the person's token and reads the permissions GitHub
/// reports for **that token's user**: `pull` for [`Need::Read`], `push` for [`Need::Write`].
///
/// Closed on every doubt: a repository the token cannot see (`404`, `403`), one that moved (a
/// redirect is never followed), one that is named differently, or an answer with no `permissions`
/// is "may not". `401` is [`RepoAccessError::TokenRejected`]; a transport failure, a timeout, a
/// `5xx` or an answer that is not JSON is [`RepoAccessError::Unreachable`]. The token is sent to
/// the one API root the deployment names, and appears in no error and no log.
#[derive(Clone)]
pub struct GitHubRepoAccess {
    http: reqwest::Client,
    api_base: String,
}

impl fmt::Debug for GitHubRepoAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubRepoAccess")
            .field("api_base", &self.api_base)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Repo {
    full_name: String,
    permissions: Option<Permissions>,
}

#[derive(Deserialize)]
struct Permissions {
    #[serde(default)]
    pull: bool,
    #[serde(default)]
    push: bool,
}

impl GitHubRepoAccess {
    /// A check against `https://api.github.com`, or `api_base` (for a Enterprise Server, or a
    /// mock in a test). `None` when no HTTP client can be built.
    pub fn new(api_base: Option<&str>) -> Option<Self> {
        let http = reqwest::Client::builder()
            .user_agent(AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;
        Some(Self {
            http,
            api_base: api_base
                .unwrap_or(DEFAULT_API_BASE)
                .trim_end_matches('/')
                .to_owned(),
        })
    }
}

/// A GitHub login or repository name: what cannot change the path it is put in.
fn plain(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[async_trait]
impl RepoAccess for GitHubRepoAccess {
    async fn may(
        &self,
        token: &SecretString,
        owner: &str,
        name: &str,
        need: Need,
    ) -> Result<bool, RepoAccessError> {
        if !plain(owner) || !plain(name) {
            return Ok(false);
        }
        let mut response = self
            .http
            .get(format!("{}/repos/{owner}/{name}", self.api_base))
            .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
            .header(ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
            .header(USER_AGENT, AGENT)
            .send()
            .await
            .map_err(|_| RepoAccessError::Unreachable)?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => return Err(RepoAccessError::TokenRejected),
            // Not visible to this person, or a rate limit or an SSO wall: no. A moved repository
            // is another one than the one named.
            StatusCode::NOT_FOUND | StatusCode::FORBIDDEN | StatusCode::GONE => return Ok(false),
            status if status.is_redirection() || status.is_client_error() => return Ok(false),
            _ => return Err(RepoAccessError::Unreachable),
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| RepoAccessError::Unreachable)?
        {
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(RepoAccessError::Unreachable);
            }
            body.extend_from_slice(&chunk);
        }
        let repo: Repo = serde_json::from_slice(&body).map_err(|_| RepoAccessError::Unreachable)?;
        if !repo
            .full_name
            .eq_ignore_ascii_case(&format!("{owner}/{name}"))
        {
            return Ok(false);
        }
        Ok(repo.permissions.is_some_and(|p| match need {
            Need::Read => p.pull,
            Need::Write => p.push,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const SENTINEL: &str = "ghu_sentinel_person_token_0123456789";

    fn token() -> SecretString {
        SecretString::from(SENTINEL.to_owned())
    }

    async fn serving(repo: ResponseTemplate) -> (MockServer, GitHubRepoAccess) {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/alpha"))
            .and(header(
                "authorization",
                format!("Bearer {SENTINEL}").as_str(),
            ))
            .respond_with(repo)
            .mount(&server)
            .await;
        let access = GitHubRepoAccess::new(Some(&server.uri())).unwrap();
        (server, access)
    }

    fn repo(pull: bool, push: bool) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "full_name": "Acme/Alpha",
            "permissions": {"admin": false, "push": push, "pull": pull}
        }))
    }

    #[tokio::test]
    async fn read_needs_pull_and_write_needs_push() {
        let (_server, access) = serving(repo(true, false)).await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Read).await,
            Ok(true)
        );
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Write).await,
            Ok(false)
        );
        let (_server, access) = serving(repo(true, true)).await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Write).await,
            Ok(true)
        );
    }

    #[tokio::test]
    async fn a_repository_the_person_cannot_see_is_a_no() {
        for status in [404, 403, 410, 301, 307] {
            let (_server, access) = serving(ResponseTemplate::new(status)).await;
            assert_eq!(
                access.may(&token(), "acme", "alpha", Need::Read).await,
                Ok(false),
                "status {status}"
            );
        }
    }

    #[tokio::test]
    async fn a_rejected_token_is_not_a_no() {
        let (_server, access) = serving(ResponseTemplate::new(401)).await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Read).await,
            Err(RepoAccessError::TokenRejected)
        );
    }

    #[tokio::test]
    async fn a_host_that_fails_gives_no_answer() {
        let (_server, access) = serving(ResponseTemplate::new(503)).await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Read).await,
            Err(RepoAccessError::Unreachable)
        );
        let (_server, access) = serving(ResponseTemplate::new(200).set_body_string("<html>")).await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Read).await,
            Err(RepoAccessError::Unreachable)
        );
        // A stopped host: the port is closed.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let access = GitHubRepoAccess::new(Some(&format!("http://127.0.0.1:{port}"))).unwrap();
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Read).await,
            Err(RepoAccessError::Unreachable)
        );
    }

    #[tokio::test]
    async fn an_answer_without_permissions_or_for_another_name_is_a_no() {
        let (_server, access) =
            serving(ResponseTemplate::new(200).set_body_json(json!({"full_name": "acme/alpha"})))
                .await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Read).await,
            Ok(false)
        );
        let (_server, access) = serving(ResponseTemplate::new(200).set_body_json(
            json!({"full_name": "acme/beta", "permissions": {"pull": true, "push": true}}),
        ))
        .await;
        assert_eq!(
            access.may(&token(), "acme", "alpha", Need::Write).await,
            Ok(false)
        );
    }

    #[tokio::test]
    async fn a_name_that_could_change_the_path_is_never_sent() {
        let (server, access) = serving(repo(true, true)).await;
        for (owner, name) in [
            ("acme", "../x"),
            ("a/b", "alpha"),
            ("acme", ""),
            ("..", "x"),
        ] {
            assert_eq!(
                access.may(&token(), owner, name, Need::Read).await,
                Ok(false)
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn debug_prints_no_token() {
        let access = GitHubRepoAccess::new(None).unwrap();
        assert!(!format!("{access:?}").contains("ghu_"));
    }
}
