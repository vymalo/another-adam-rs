//! What the coder asked of GitHub, in the journals of mock-github (the REST API) and mock-github-mcp (the MCP server),
//! and with which credentials.

use anyhow::Result;
use serde_json::{Value, json};

use super::super::super::a2a::{now_ms, text};
use super::super::super::journal::{Journal, authorization, body};
use super::remote::library_requests;
use super::{Auth, Run, Variant};
use crate::util::{Report, env_or};

/// The bearer with which the coder lists the MCP server's tools when it starts, before it has a call's credentials.
const LISTING: &str = "Bearer ghs_adam_listing_only";
const INSTALLATION: &str = "Bearer ghs_mockinstallationtoken";
/// The accounts of GITHUB_APP_OWNERS in dev/compose.github-app.yaml.
const OWNERS: [&str; 3] = ["local", "scratch", "other-org"];

pub struct Mocks {
    pub github: Journal,
    mcp: Journal,
    openai: Journal,
    /// How often the git server had been asked for `local/library` before this run.
    pub library_before: usize,
}

/// What the journals that are not reset held before the run.
pub struct Before {
    calls: u64,
    branch_calls: u64,
    model_saw: u64,
    /// A run before this one, as a GitHub App, carried that run's installation token.
    since: u64,
}

fn mcp_pattern(method: &str, tool: Option<&str>) -> Value {
    let path = |expression: &str, value: &str| json!({"matchesJsonPath": {"expression": expression, "equalTo": value}});
    let mut patterns = vec![path("$.method", method)];
    patterns.extend(tool.map(|t| path("$.params.name", t)));
    json!({"method": "POST", "urlPath": "/mcp", "bodyPatterns": patterns})
}

impl Auth {
    /// Whether a call carried the coder's credentials: the token of the stack, or an installation token.
    fn accepts(self, bearer: &str) -> bool {
        match self {
            Auth::Token => bearer == format!("Bearer {}", stack_token()),
            Auth::App => bearer.starts_with(INSTALLATION),
        }
    }
}

/// An empty token is one, as in compose.yaml.
fn stack_token() -> String {
    std::env::var("MOCK_GITHUB_TOKEN").unwrap_or_else(|_| "dev-github-token".into())
}

/// Three base64url parts, the first a JSON object: a signed JWT, never an installation token.
fn is_jwt(bearer: &str) -> bool {
    let Some(token) = bearer.strip_prefix("Bearer eyJ") else {
        return false;
    };
    let parts: Vec<_> = token.split('.').collect();
    let base64url = |p: &&str| {
        let of = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        !p.is_empty() && p.chars().all(of)
    };
    parts.len() == 3 && parts.iter().all(base64url)
}

impl Mocks {
    pub fn of(variant: Variant) -> Result<Self> {
        let library = variant == Variant::SecondRepo;
        Ok(Self {
            github: Journal::github()?,
            mcp: Journal::at("MOCK_GITHUB_MCP_URL", "MOCK_GITHUB_MCP_PORT", "8085")?,
            openai: Journal::at("MOCK_OPENAI_URL", "MOCK_OPENAI_PORT", "8081")?,
            library_before: if library { library_requests()? } else { 0 },
        })
    }

    /// Empties mock-github's journal and reads the others. They are not reset: the coder connected the MCP server when it
    /// started, before this run.
    pub fn before(&self) -> Result<Before> {
        self.github.reset()?;
        Ok(Before {
            calls: self.mcp.count(mcp_pattern("tools/call", None))?,
            branch_calls: self
                .mcp
                .count(mcp_pattern("tools/call", Some("list_branches")))?,
            model_saw: self.model_saw_branches()?,
            since: now_ms(),
        })
    }

    /// The requests to the model whose history holds the answer of the script's `github__list_branches` call.
    fn model_saw_branches(&self) -> Result<u64> {
        let output =
            "$.input[?(@.type == 'function_call_output' && @.call_id == 'coder-gh-1')].output";
        self.openai.count(json!({
            "method": "POST", "urlPathPattern": "(/v1)?/responses",
            "bodyPatterns": [{"matchesJsonPath": {"expression": output, "contains": "main"}}]
        }))
    }

    /// The coder reads GitHub through the MCP server. The dev stack's mcp.json holds no credential: the coder sends each
    /// call's own (ADR 0017, D4).
    pub fn check_mcp(
        &self,
        report: &mut Report,
        run: &Run,
        auth: Auth,
        before: &Before,
    ) -> Result<()> {
        for method in ["initialize", "tools/list"] {
            let n = self.mcp.count(mcp_pattern(method, None))?;
            report.check(
                n >= 1,
                format!("mock-github-mcp saw {method} ({n})"),
                format!("mock-github-mcp saw no {method} (is the dev mcp.json mounted?)"),
            );
        }
        let lists = self.mcp.find(mcp_pattern("tools/list", None))?;
        let wrong = lists.iter().filter(|r| authorization(r) != LISTING).count();
        report.check(
            wrong == 0,
            "every tools/list carried the placeholder of the start, not a credential",
            format!("{wrong} tools/list did not carry '{LISTING}'"),
        );

        // Only the default script reads something over MCP: the branches, right after preparing the workspace.
        let want = u64::from(run.variant == Variant::Default);
        let calls = self.mcp.count(mcp_pattern("tools/call", None))? - before.calls;
        let branch = mcp_pattern("tools/call", Some("list_branches"));
        let branches = self.mcp.count(branch)? - before.branch_calls;
        report.check(
            calls == want && branches == want,
            format!("mock-github-mcp saw {want} tools/call in this run, as the script says"),
            format!("mock-github-mcp saw {calls} tools/call in this run, {branches} of list_branches, want {want}"),
        );
        if want == 0 {
            return Ok(());
        }
        let calls = self.mcp.find(mcp_pattern("tools/call", None))?;
        let of_run = |r: &&Value| r["loggedDate"].as_u64().unwrap_or(0) >= before.since;
        let calls: Vec<_> = calls.iter().filter(of_run).collect();
        let good = calls
            .iter()
            .filter(|r| auth.accepts(authorization(r)))
            .count();
        report.check(
            good == 1 && calls.len() == 1,
            "the tools/call carried the coder's credentials",
            format!(
                "{good} of {} tools/call of this run carried the coder's credentials, want 1 of 1",
                calls.len()
            ),
        );
        report.check(
            self.model_saw_branches()? > before.model_saw,
            "the model was given the answer, with the branch main",
            "the model was not given the answer of github__list_branches",
        );
        Ok(())
    }

    /// Exactly one pull request, from the branch to main.
    pub fn check_pull_request(&self, report: &mut Report, repo: &str, branch: &str) -> Result<()> {
        let pulls = self.github.pulls()?;
        let of_repo = pulls
            .iter()
            .filter(|r| r["url"] == format!("/repos/{repo}/pulls"))
            .count();
        report.check(
            pulls.len() == 1 && of_repo == 1,
            format!("mock-github saw exactly one pull request, on {repo}"),
            format!(
                "mock-github saw {} pull requests, {of_repo} on {repo}, want 1",
                pulls.len()
            ),
        );
        let opened = pulls.first().map(body).unwrap_or_default();
        // A head may be written `<owner>:<branch>`.
        let head = text(&opened["head"]).rsplit(':').next().unwrap_or("");
        report.check(
            !branch.is_empty() && head == branch && opened["base"] == "main",
            format!("it is from {head} to main"),
            format!(
                "it is from '{head}' to {}, want from '{branch}' to main",
                opened["base"]
            ),
        );
        Ok(())
    }

    /// Every call to the repositories' API carried the coder's credentials. As a GitHub App, it traded a JWT for them.
    pub fn check_credentials(&self, report: &mut Report, auth: Auth) -> Result<()> {
        let calls = self.github.find(json!({"urlPathPattern": "/repos/.*"}))?;
        let good = calls
            .iter()
            .filter(|r| auth.accepts(authorization(r)))
            .count();
        let n = calls.len();
        report.check(
            n >= 1 && good == n,
            format!("all {n} calls to the repositories' API carried the coder's credentials"),
            format!("{good} of {n} calls to the repositories' API carried the coder's credentials (GITHUB_AUTH says how the stack was started)"),
        );
        if auth == Auth::Token {
            return Ok(());
        }
        let trade = json!({"method": "POST", "urlPath": "/app/installations/67890/access_tokens"});
        let trades = self.github.find(trade)?;
        report.check(
            !trades.is_empty() && trades.iter().all(|r| is_jwt(authorization(r))),
            format!("the coder traded a JWT for an installation token ({} time(s))", trades.len()),
            format!("mock-github saw {} trades for an installation token, want at least 1, all with a JWT", trades.len()),
        );
        if env_or("EXPECT_INSTALLATION_LOOKUP", "") == "1" {
            let lookup =
                json!({"method": "GET", "urlPathPattern": "/(orgs|users)/[^/]+/installation"});
            check_lookups(report, &self.github.find(lookup)?);
        }
        Ok(())
    }
}

/// The coder found the installation of the owner with the App's JWT, for accounts on the list only.
fn check_lookups(report: &mut Report, lookups: &[Value]) {
    let owner = |r: &Value| text(&r["url"]).split('/').nth(2).unwrap_or("").to_string();
    let good = |r: &&Value| is_jwt(authorization(r)) && OWNERS.contains(&owner(r).as_str());
    let (n, ok) = (lookups.len(), lookups.iter().filter(good).count());
    let owners: Vec<_> = lookups.iter().map(owner).collect();
    report.check(
        n >= 1 && ok == n,
        format!("the coder looked up the installation of {owners:?} with a JWT"),
        format!("{ok} of {n} installation lookups ({owners:?}) had a JWT and an owner of {OWNERS:?}; want at least 1 (is this the first run after the coder started?)"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jwt_is_no_installation_token() {
        assert!(is_jwt("Bearer eyJhbGci.eyJpc3Mi.c2ln_-"));
        for bearer in [
            "Bearer ghs_mockinstallationtoken1",
            "Bearer eyJhbGci.x",
            "Bearer eyJa..b",
            "eyJa.b.c",
            "",
        ] {
            assert!(!is_jwt(bearer), "{bearer}");
        }
        assert!(Auth::App.accepts("Bearer ghs_mockinstallationtoken1"));
        assert!(!Auth::App.accepts("Bearer eyJhbGci.eyJpc3Mi.c2ln"));
        assert!(!Auth::Token.accepts("Bearer ghs_mockinstallationtoken1"));
    }

    #[test]
    fn a_lookup_needs_a_jwt_and_a_listed_owner() {
        let lookup = |owner: &str, bearer: &str| json!({"url": format!("/orgs/{owner}/installation"), "headers": {"Authorization": bearer}});
        let passes = |lookups: &[Value]| {
            let mut report = Report::default();
            check_lookups(&mut report, lookups);
            !report.failed()
        };
        let jwt = "Bearer eyJa.b.c";
        assert!(passes(&[lookup("local", jwt)]));
        assert!(!passes(&[]));
        assert!(!passes(&[lookup("local", jwt), lookup("stranger", jwt)]));
        assert!(!passes(&[lookup("local", "Bearer ghs_x")]));
    }
}
