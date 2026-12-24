//! The request journal of a WireMock of the dev stack: what the agent really sent to it.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::a2a::{address, fetch};
use crate::util::{Cmd, TempDir};

pub struct Journal {
    url: String,
    work: TempDir,
}

impl Journal {
    /// The mock at the address in `url_var`, or on this machine at the port in `port_var`.
    pub fn at(url_var: &str, port_var: &str, port: &str) -> Result<Self> {
        Ok(Self {
            url: address(url_var, port_var, port),
            work: TempDir::new("journal")?,
        })
    }

    pub fn github() -> Result<Self> {
        Self::at("MOCK_GITHUB_URL", "MOCK_GITHUB_PORT", "8082")
    }

    fn ask(&self, path: &str, pattern: Option<&Value>) -> Result<Value> {
        let url = format!("{}/__admin/{path}", self.url);
        let headers = "Content-Type: application/json\n";
        let answer = fetch(&self.work, &url, headers, pattern, 30)?;
        if let Some(problem) = answer.problem() {
            bail!("the mock at {url}: {problem}");
        }
        serde_json::from_str(&answer.body).with_context(|| format!("read the journal at {url}"))
    }

    fn requests(answer: &Value) -> Result<Vec<Value>> {
        let requests = answer["requests"].as_array().cloned();
        requests.context("the journal has no requests member")
    }

    /// Every request, each under `request`.
    pub fn all(&self) -> Result<Vec<Value>> {
        Self::requests(&self.ask("requests", None)?)
    }

    /// The requests that match a WireMock pattern.
    pub fn find(&self, pattern: Value) -> Result<Vec<Value>> {
        Self::requests(&self.ask("requests/find", Some(&pattern))?)
    }

    pub fn count(&self, pattern: Value) -> Result<u64> {
        let answer = self.ask("requests/count", Some(&pattern))?;
        answer["count"].as_u64().context("the journal has no count")
    }

    /// Forgets the requests, so what it holds afterwards is this run's.
    pub fn reset(&self) -> Result<()> {
        let url = format!("{}/__admin/requests", self.url);
        let out = Cmd::new("curl")
            .args([
                "-sSf",
                "--max-time",
                "30",
                "--noproxy",
                "127.0.0.1,localhost",
            ])
            .args(["-X", "DELETE", &url])
            .capture()?;
        if !out.success() {
            bail!("empty the journal at {url}: {}", out.stderr.trim());
        }
        Ok(())
    }

    /// The pull requests opened on any repository.
    pub fn pulls(&self) -> Result<Vec<Value>> {
        self.find(json!({"method": "POST", "urlPathPattern": "/repos/.*/pulls"}))
    }
}

/// The JSON body of a request.
pub fn body(request: &Value) -> Value {
    let text = request["body"].as_str().unwrap_or("");
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// Its `Authorization` header, or nothing.
pub fn authorization(request: &Value) -> &str {
    let headers = request["headers"].as_object();
    let mut named = headers.into_iter().flatten();
    named
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .and_then(|(_, value)| value.as_str())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_is_found_in_any_case() {
        assert_eq!(
            authorization(&json!({"headers": {"AUTHORIZATION": "Bearer x"}})),
            "Bearer x"
        );
        assert_eq!(authorization(&json!({"headers": {}})), "");
    }

    #[test]
    fn a_body_is_read_as_json() {
        assert_eq!(body(&json!({"body": "{\"a\": 1}"}))["a"], 1);
        assert!(body(&json!({})).is_null());
    }

    #[test]
    fn a_journal_that_cannot_be_read_is_an_error() {
        let work = TempDir::new("journal-test").unwrap();
        let journal = Journal {
            url: "http://127.0.0.1:1".into(),
            work,
        };
        assert!(journal.pulls().is_err() && journal.reset().is_err());
    }
}
