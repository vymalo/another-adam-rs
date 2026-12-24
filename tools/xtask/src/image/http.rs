//! A running adam-agent (either profile), over HTTP: liveness, the public agent card and fail-closed authentication, in
//! one of two modes (ADR 0108).
//!
//! * `EXPECT_STANDARD=false`, the default, is what the image serves with no opt-in: the card lists no interface, and
//!   none of the standard bindings, Swagger UI, the OpenAPI document or the aliases of earlier drafts is served, with a
//!   token or without; a bearer token is no credential on /rpc.
//! * `EXPECT_STANDARD=true` is an agent started with `A2A_BINDINGS=standard` and `A2A_DOCS=true`: the card lists JSONRPC
//!   then HTTP+JSON at one URL, Swagger UI and the OpenAPI document are public (ADR 0031), both bindings fail closed,
//!   the aliases are 404, and one task whose model answers in text completes.
//!
//! The model behind the agent must be docker/coder/test/fake-model.py, which answers "Nothing to do." without calling a
//! tool. That reply asks nothing and leaves no work behind, so the task completes with that text.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::util::{Cmd, Report, TempDir, env_or};

const BUILD: &str = "https://agents.vymalo.com/a2a/extensions/build/v1";

/// What the agent is says what is expected. The defaults are the coder's.
pub struct Expect {
    /// The agent was started with `A2A_BINDINGS=standard` and `A2A_DOCS=true`.
    pub standard: bool,
    /// The name on the agent card.
    pub name: String,
    /// The id of a skill the card lists.
    pub skill: String,
    /// The state the task reaches.
    pub state: String,
    /// The commit the image was built from. Unset, the card's version only has to carry build metadata.
    pub revision: Option<String>,
}

impl Expect {
    pub fn from_env() -> Result<Self> {
        let standard = match env_or("EXPECT_STANDARD", "false").as_str() {
            "true" => true,
            "false" => false,
            other => bail!("EXPECT_STANDARD is true or false, got '{other}'"),
        };
        Ok(Self {
            standard,
            name: env_or("EXPECT_NAME", "Adam"),
            skill: env_or("EXPECT_SKILL", "coding-task"),
            state: env_or("EXPECT_STATE", "TASK_STATE_COMPLETED"),
            revision: Some(env_or("EXPECT_REVISION", "")).filter(|r| !r.is_empty()),
        })
    }
}

struct Reply {
    /// The status; 0 when there was no answer.
    code: u16,
    headers: String,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    /// The start of the body, for a message.
    fn head(&self) -> String {
        self.body.chars().take(400).collect()
    }
}

struct Client {
    base: String,
    work: TempDir,
}

impl Client {
    /// `GET path`, or `POST path` with a body, with a bearer token or without.
    fn ask(&self, path: &str, token: Option<&str>, body: Option<&Value>) -> Result<Reply> {
        let file = |name: &str| -> PathBuf { self.work.path().join(name) };
        for name in ["body", "headers"] {
            std::fs::write(file(name), "").context("write a scratch file")?;
        }
        let mut cmd = Cmd::new("curl")
            .args(["-s", "--max-time", "30", "-w", "%{http_code}", "-o"])
            .arg(file("body"))
            .arg("-D")
            .arg(file("headers"));
        if let Some(token) = token {
            cmd = cmd.args(["-H", &format!("Authorization: Bearer {token}")]);
        }
        if let Some(body) = body {
            cmd = cmd
                .args(["-X", "POST", "-H", "Content-Type: application/json", "-d"])
                .arg(body.to_string());
        }
        let out = cmd.arg(format!("{}{path}", self.base)).capture()?;
        let read = |name: &str| {
            std::fs::read(file(name))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        };
        Ok(Reply {
            code: out.stdout.trim().parse().unwrap_or(0),
            headers: read("headers"),
            body: read("body"),
        })
    }

    fn get(&self, path: &str, token: Option<&str>) -> Result<Reply> {
        self.ask(path, token, None)
    }
}

/// The `build/v1` parameters of a card (ADR 0028).
fn build(card: &Value) -> Value {
    card["capabilities"]["extensions"]
        .as_array()
        .and_then(|all| all.iter().find(|e| e["uri"] == BUILD))
        .map(|e| e["params"].clone())
        .unwrap_or(Value::Null)
}

/// The agent card is public and says who the agent is, which build answers and which agent files it runs, so a thread
/// export can tell which build produced an answer.
fn check_card(reply: &Reply, expect: &Expect, report: &mut Report) {
    let card = reply.json();
    let (code, name) = (reply.code, &expect.name);
    report.check(
        code == 200 && card["name"] == *name,
        format!("the agent card is public and names the agent {name}"),
        format!(
            "agent card: status {code}, name {}, want {name}",
            card["name"]
        ),
    );
    let skill = &expect.skill;
    let listed = card["skills"]
        .as_array()
        .is_some_and(|all| all.iter().any(|s| s["id"] == *skill));
    report.check(
        listed,
        format!("the agent card lists the {skill} skill"),
        format!("the agent card lacks the {skill} skill"),
    );
    let schemes = card
        .get("securitySchemes")
        .or_else(|| card.get("security_schemes"));
    report.check(
        schemes
            .and_then(Value::as_object)
            .is_some_and(|s| !s.is_empty()),
        "the agent card declares a security scheme",
        "the agent card declares no security scheme",
    );

    let version = card["version"].as_str().unwrap_or("");
    let metadata = version.split_once('+').map_or("", |(_, m)| m);
    match &expect.revision {
        Some(revision) => {
            let short: String = revision.chars().take(7).collect();
            report.check(
                version.ends_with(&format!("+{short}")),
                format!("the card's version {version} ends with the build's revision +{short}"),
                format!("the card's version is '{version}', want build metadata +{short}"),
            );
            let got = build(&card)["revision"].clone();
            report.check(
                got == *revision,
                format!("build/v1 says the revision {revision}"),
                format!("build/v1 says revision {got}, want {revision}"),
            );
        }
        None => report.check(
            !metadata.is_empty(),
            format!("the card's version {version} carries build metadata"),
            format!("the card's version is '{version}', want semver build metadata (+<revision> or +unknown)"),
        ),
    }
    report.check(
        build(&card)["folderDigest"]
            .as_str()
            .is_some_and(|d| d.starts_with("sha256:")),
        "build/v1 says the digest of the agent files",
        "build/v1 does not say a sha256 folderDigest",
    );

    // Two interfaces at the same URL, JSON-RPC first (clients that take the first are unchanged), or none.
    let interfaces = card["supportedInterfaces"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let shown = json!(interfaces);
    if expect.standard {
        let bindings: Vec<_> = interfaces.iter().map(|i| &i["protocolBinding"]).collect();
        report.check(
            bindings == ["JSONRPC", "HTTP+JSON"]
                && interfaces.iter().all(|i| i["url"] == interfaces[0]["url"]),
            "the card lists JSONRPC then HTTP+JSON, at one URL",
            format!("the card's interfaces are {shown}, want JSONRPC then HTTP+JSON at one URL"),
        );
    } else {
        report.check(
            card.is_object() && interfaces.is_empty(),
            "the card lists no standard interface (the standard bindings are off)",
            format!("the card's interfaces are {shown}, want none without the standard bindings"),
        );
    }
}

/// Swagger UI and the OpenAPI document are public, and the page loads nothing from elsewhere (ADR 0031).
fn check_docs(client: &Client, report: &mut Report) -> Result<()> {
    let page = client.get("/docs/", None)?;
    let policy = page.headers.lines().any(|l| {
        l.to_lowercase()
            .starts_with("content-security-policy: default-src 'none'")
    });
    report.check(
        page.code == 200 && policy && page.body.contains("swagger-ui-bundle.js"),
        "GET /docs/ is public Swagger UI under a self-only CSP",
        format!(
            "GET /docs/: status {}, headers: {}",
            page.code, page.headers
        ),
    );
    let code = client.get("/docs/swagger-ui-bundle.js", None)?.code;
    report.check(
        code == 200,
        "Swagger UI's script is served from the image",
        format!("GET /docs/swagger-ui-bundle.js is {code}"),
    );
    let reply = client.get("/openapi.json", None)?;
    let api = reply.json();
    let documented = [
        &api["paths"]["/message:send"]["post"],
        &api["paths"]["/"]["post"],
        &api["components"]["securitySchemes"]["bearer"],
    ];
    report.check(
        reply.code == 200 && api["openapi"] == "3.1.0" && documented.iter().all(|v| !v.is_null()),
        "GET /openapi.json is public and documents both bindings and the bearer scheme",
        format!(
            "GET /openapi.json: status {}, body: {}",
            reply.code,
            reply.head()
        ),
    );
    Ok(())
}

/// Nothing documents the standard bindings: the routes are not there (404 with a token; without one the auth layer may
/// answer first), never 200.
fn check_no_docs(client: &Client, token: &str, report: &mut Report) -> Result<()> {
    for path in ["/docs/", "/docs/swagger-ui-bundle.js", "/openapi.json"] {
        let code = client.get(path, None)?.code;
        report.check(
            [401, 404].contains(&code),
            format!("GET {path} is not served without the standard bindings ({code})"),
            format!("GET {path} is {code} without the standard bindings, want 401 or 404"),
        );
        let code = client.get(path, Some(token))?.code;
        report.check(
            code == 404,
            format!("GET {path} with the token is 404"),
            format!("GET {path} with the token is {code}, want 404"),
        );
    }
    Ok(())
}

/// One line for a status that must be exactly this.
fn want(report: &mut Report, what: &str, code: u16, wanted: u16) {
    report.check(
        code == wanted,
        format!("{what} is {wanted}"),
        format!("{what} is {code}, want {wanted}"),
    );
}

/// Both bindings fail closed, and a task with the token completes.
fn check_bindings(
    client: &Client,
    token: &str,
    expect: &Expect,
    rpc: &Value,
    report: &mut Report,
) -> Result<()> {
    let prefix = token.get(..1).unwrap_or("");
    for (what, bad) in [
        ("without a token", None),
        ("with a wrong token", Some("wrong-token")),
        ("with a token prefix", Some(prefix)),
    ] {
        let code = client.ask("/", bad, Some(rpc))?.code;
        want(report, &format!("POST / {what}"), code, 401);
    }
    let code = client.get("/tasks", None)?.code;
    want(report, "GET /tasks (HTTP+JSON) without a token", code, 401);
    let code = client.get("/tasks", Some(token))?.code;
    want(report, "GET /tasks (HTTP+JSON) with the token", code, 200);
    // The aliases of earlier drafts are gone, with the token too.
    let code = client
        .ask("/message/send", Some(token), Some(&json!({})))?
        .code;
    want(report, "the alias /message/send", code, 404);

    let reply = client.ask("/", Some(token), Some(rpc))?;
    let result = &reply.json()["result"];
    let status = if result["task"].is_object() {
        &result["task"]["status"]
    } else {
        &result["status"]
    };
    report.check(
        reply.code == 200 && status["state"] == expect.state,
        format!("SendMessage leaves the task in {}", expect.state),
        format!(
            "SendMessage: status {}, state {}, want {}, body: {}",
            reply.code,
            status["state"],
            expect.state,
            reply.head()
        ),
    );
    let mut texts = Vec::new();
    collect_texts(result, &mut texts);
    report.check(
        texts.iter().any(|t| t.contains("Nothing to do.")),
        "the task carries the model's text",
        format!("the task does not carry the model's text: {texts:?}"),
    );
    Ok(())
}

/// Every string under a key `text`, at any depth.
fn collect_texts<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::Object(map) => {
            out.extend(map.get("text").and_then(Value::as_str));
            map.values().for_each(|v| collect_texts(v, out));
        }
        Value::Array(all) => all.iter().for_each(|v| collect_texts(v, out)),
        _ => {}
    }
}

/// No JSON-RPC at `POST /` and no HTTP+JSON, with the token or without. The bearer is no credential on /rpc, and without
/// `VERIFY_REDIS_URL` there is no /rpc: no answer of 2xx in any case.
fn check_no_bindings(client: &Client, token: &str, rpc: &Value, report: &mut Report) -> Result<()> {
    let code = client.ask("/", None, Some(rpc))?.code;
    want(report, "POST / without a token", code, 401);
    for path in ["/", "/message:send", "/rpc/procedure.sendMessage"] {
        let code = client.ask(path, Some(token), Some(rpc))?.code;
        report.check(
            refused(code),
            format!("POST {path} with the token is not served ({code})"),
            format!("POST {path} with the token is {code}: it is served, or nothing answers"),
        );
    }
    let code = client.get("/tasks", None)?.code;
    want(report, "GET /tasks without a token", code, 401);
    let code = client.get("/tasks", Some(token))?.code;
    want(
        report,
        "GET /tasks with the token (no HTTP+JSON binding)",
        code,
        404,
    );
    Ok(())
}

/// An answer that serves nothing. No answer at all proves nothing, so it is no refusal.
fn refused(code: u16) -> bool {
    code >= 300
}

/// Runs the checks and prints them. The caller reads the report.
pub fn run(base: &str, token: &str, expect: &Expect) -> Result<Report> {
    let mut report = Report::default();
    let client = Client {
        base: base.trim_end_matches('/').into(),
        work: TempDir::new("http-smoke")?,
    };
    let started = Instant::now();
    let mut code = client.get("/healthz", None)?.code;
    while code != 200 && started.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_secs(1));
        code = client.get("/healthz", None)?.code;
    }
    report.check(
        code == 200,
        "GET /healthz is 200",
        format!("GET /healthz is {code}, want 200 within 60 s"),
    );

    let card = client.get("/.well-known/agent-card.json", None)?;
    check_card(&card, expect, &mut report);

    let rpc = json!({"jsonrpc": "2.0", "id": 1, "method": "SendMessage", "params": {"message": {
        "messageId": "smoke-1", "role": "ROLE_USER", "parts": [{"text": "Say nothing."}]}}});
    if expect.standard {
        check_docs(&client, &mut report)?;
        check_bindings(&client, token, expect, &rpc, &mut report)?;
    } else {
        check_no_docs(&client, token, &mut report)?;
        check_no_bindings(&client, token, &rpc, &mut report)?;
    }
    let code = client.get("/some/other/path", None)?.code;
    report.check(
        [401, 404].contains(&code),
        format!("an unknown route is not served ({code})"),
        format!("an unknown route is {code}"),
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(standard: bool) -> Value {
        let interfaces = json!([
            {"protocolBinding": "JSONRPC", "url": "http://a/"},
            {"protocolBinding": "HTTP+JSON", "url": "http://a/"},
        ]);
        json!({
            "name": "Adam", "version": "0.1.0+abcdef1",
            "skills": [{"id": "coding-task"}],
            "securitySchemes": {"bearer": {}},
            "capabilities": {"extensions": [
                {"uri": "x"},
                {"uri": BUILD, "params": {"revision": "abcdef1234", "folderDigest": "sha256:0"}},
            ]},
            "supportedInterfaces": if standard { interfaces } else { json!([]) },
        })
    }

    fn failed(card: &Value, standard: bool) -> bool {
        let reply = Reply {
            code: 200,
            headers: String::new(),
            body: card.to_string(),
        };
        let expect = Expect {
            standard,
            name: "Adam".into(),
            skill: "coding-task".into(),
            state: "TASK_STATE_COMPLETED".into(),
            revision: Some("abcdef1234".into()),
        };
        let mut report = Report::default();
        check_card(&reply, &expect, &mut report);
        report.failed()
    }

    #[test]
    fn a_good_card_passes_and_each_fault_fails() {
        for standard in [false, true] {
            assert!(!failed(&card(standard), standard));
            assert!(
                failed(&card(standard), !standard),
                "the other mode's interfaces"
            );
        }
        for (key, value) in [
            ("name", json!("Eve")),
            ("version", json!("0.1.0")),
            ("skills", json!([])),
            ("securitySchemes", json!({})),
            ("capabilities", json!({})),
        ] {
            let mut bad = card(true);
            bad[key] = value;
            assert!(failed(&bad, true), "{key}");
        }
        let mut two_urls = card(true);
        two_urls["supportedInterfaces"][1]["url"] = json!("http://b/");
        assert!(failed(&two_urls, true));
        assert!(failed(&Value::Null, false), "no card at all");
    }

    #[test]
    fn the_texts_of_a_task_are_found_at_any_depth() {
        let task = json!({"history": [{"parts": [{"text": "a"}]}], "status": {"message": {"parts": [{"text": "b"}]}}});
        let mut texts = Vec::new();
        collect_texts(&task, &mut texts);
        assert_eq!(texts, ["a", "b"]);
    }

    #[test]
    fn silence_is_no_refusal() {
        assert!(refused(401) && refused(404));
        assert!(!refused(200) && !refused(0));
    }
}
