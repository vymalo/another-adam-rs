//! An agent of the dev stack over A2A 1.0 (JSON-RPC, answered as server-sent events), through curl, and what its stream
//! said. The bearer token goes to curl on its standard input, never on its command line.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::util::{Captured, Cmd, Report, TempDir, env_or};

pub const COMPLETED: &str = "TASK_STATE_COMPLETED";
pub const INPUT_REQUIRED: &str = "TASK_STATE_INPUT_REQUIRED";

/// The extensions the jobs activate or look for.
pub mod uri {
    pub const A2UI: &str = "https://a2ui.org/a2a-extension/a2ui/v1.0";
    pub const COMMANDS: &str = "https://agents.vymalo.com/a2a/extensions/commands/v1";
    pub const MODEL_PICK: &str = "https://agents.vymalo.com/a2a/extensions/model-pick/v1";
    pub const PROMOTION: &str = "https://agents.vymalo.com/a2a/extensions/promotion/v1";
    pub const QUESTIONS: &str = "https://agents.vymalo.com/a2a/extensions/questions/v1";
    pub const REASONING: &str = "https://agents.vymalo.com/a2a/extensions/reasoning/v1";
    pub const STEPS: &str = "https://agents.vymalo.com/a2a/extensions/steps/v1";
    pub const TEXT_STREAM: &str = "https://agents.vymalo.com/a2a/extensions/text-stream/v1";
    pub const THREAD_TOOLS: &str = "https://agents.vymalo.com/a2a/extensions/thread-tools/v1";
    pub const UI_CATALOG: &str = "https://agents.vymalo.com/a2a/extensions/ui-catalog/v2";
    pub const UPLOADS: &str = "https://agents.vymalo.com/a2a/extensions/uploads/v1";
    pub const USAGE: &str = "https://agents.vymalo.com/a2a/extensions/usage/v1";
}

/// Milliseconds since 1970.
pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| d.as_millis() as u64)
}

static IDS: AtomicU32 = AtomicU32::new(0);

/// An id no other message has. The id names the task (same agent, no context: same id, same task).
pub fn fresh_id(prefix: &str) -> String {
    let n = IDS.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{}-{n}", now_ms(), std::process::id())
}

/// The address in `url_var`, or this machine at the port in `port_var`, without a slash at its end.
pub fn address(url_var: &str, port_var: &str, port: &str) -> String {
    let local = format!("http://127.0.0.1:{}", env_or(port_var, port));
    env_or(url_var, &local).trim_end_matches('/').into()
}

/// A number of seconds in the environment.
pub fn seconds(name: &str, default: u64) -> Result<u64> {
    let text = env_or(name, &default.to_string());
    text.parse()
        .with_context(|| format!("{name} must be a number of seconds, not '{text}'"))
}

/// A message of the person.
pub fn message(prefix: &str, text: &str) -> Value {
    json!({"messageId": fresh_id(prefix), "role": "ROLE_USER", "parts": [{"text": text}]})
}

/// Adds a part after the text.
pub fn add_part(message: &mut Value, part: Value) {
    if let Some(parts) = message["parts"].as_array_mut() {
        parts.push(part);
    }
}

/// The call that sends a message and streams what follows.
pub fn send_request(message: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": "1", "method": "SendStreamingMessage", "params": {"message": message}})
}

/// What curl brought back.
pub struct Answer {
    pub code: u16,
    pub body: String,
    /// Why there is no whole answer: a timeout, a refused connection.
    pub broken: Option<String>,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    /// Why this is no good answer, if it is not.
    pub fn problem(&self) -> Option<String> {
        let head = head(&self.body, 300);
        match &self.broken {
            Some(why) => Some(why.clone()),
            None if self.code != 200 => Some(format!("HTTP {}: {head}", self.code)),
            None => None,
        }
    }
}

/// The start of a text, for a message.
pub fn head(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

pub struct Agent {
    pub url: String,
    token: String,
    timeout: u64,
    extensions: String,
    work: TempDir,
}

impl Agent {
    pub fn new(url: &str, token: &str, timeout: u64) -> Result<Self> {
        Ok(Self {
            url: url.trim_end_matches('/').into(),
            token: token.into(),
            timeout,
            extensions: String::new(),
            work: TempDir::new("a2a")?,
        })
    }

    /// The service `coder`: `CODER_URL` or `CODER_PORT`, `CODER_TOKEN` and `TIMEOUT`.
    pub fn coder(timeout: u64) -> Result<Self> {
        let url = address("CODER_URL", "CODER_PORT", "8080");
        let token = env_or("CODER_TOKEN", "dev-token");
        Self::new(&url, &token, seconds("TIMEOUT", timeout)?)
    }

    /// The service `agent`: `AGENT_URL` or `AGENT_PORT`, `AGENT_TOKEN` and `TIMEOUT`.
    pub fn general() -> Result<Self> {
        let url = address("AGENT_URL", "AGENT_PORT", "8084");
        let token = env_or("AGENT_TOKEN", "dev-token");
        Self::new(&url, &token, seconds("TIMEOUT", 120)?)
    }

    /// Activates these extensions on every message.
    pub fn activating(mut self, extensions: &[&str]) -> Self {
        self.extensions = extensions.join(", ");
        self
    }

    /// The headers of an authenticated call, for the standard input of curl.
    pub fn headers(&self) -> String {
        let mut headers = format!(
            "Authorization: Bearer {}\nContent-Type: application/json\n",
            self.token
        );
        if !self.extensions.is_empty() {
            headers.push_str(&format!("A2A-Extensions: {}\n", self.extensions));
        }
        headers
    }

    /// The agent card, which is public.
    pub fn card(&self) -> Result<Answer> {
        let url = format!("{}/.well-known/agent-card.json", self.url);
        fetch(&self.work, &url, "", None, 30)
    }

    /// One JSON-RPC request with the token.
    pub fn call(&self, request: &Value) -> Result<Answer> {
        let url = format!("{}/", self.url);
        fetch(
            &self.work,
            &url,
            &self.headers(),
            Some(request),
            self.timeout,
        )
    }

    /// The status of a call without a token.
    pub fn code_without_token(&self) -> Result<u16> {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "SendMessage", "params": {}});
        let headers = "Content-Type: application/json\n";
        let url = format!("{}/", self.url);
        Ok(fetch(&self.work, &url, headers, Some(&request), 30)?.code)
    }

    /// Sends a message and reads the stream to its end: the events, and what went wrong with the call.
    pub fn stream(&self, message: &Value) -> Result<(Events, Vec<String>)> {
        self.call(&send_request(message)).map(|a| Self::read(&a))
    }

    /// `stream`, with each event given to `each` as it comes.
    pub fn follow(
        &self,
        message: &Value,
        mut each: impl FnMut(&Value),
    ) -> Result<(Events, Vec<String>)> {
        let head = self.work.path().join("head");
        std::fs::write(&head, "").context("write a scratch file")?;
        let url = format!("{}/", self.url);
        let request = send_request(message);
        let curl = curl(
            &self.work,
            &url,
            &self.headers(),
            Some(&request),
            self.timeout,
        )?;
        let mut body = String::new();
        let out = curl.arg("-D").arg(&head).arg(&url).follow(|line| {
            body.push_str(line);
            body.push('\n');
            let event = line.strip_prefix("data:").map(serde_json::from_str);
            if let Some(Ok(event)) = event {
                each(&event);
            }
        })?;
        let head = std::fs::read_to_string(&head).context("read a scratch file")?;
        let status = head.lines().rfind(|l| l.starts_with("HTTP/"));
        let code = status.and_then(|l| l.split(' ').nth(1)?.parse().ok());
        Ok(Self::read(&Answer {
            code: code.unwrap_or(0),
            body,
            broken: broken(&out, self.timeout),
        }))
    }

    fn read(answer: &Answer) -> (Events, Vec<String>) {
        let mut problems: Vec<String> = answer.problem().into_iter().collect();
        let events = match Events::parse(&answer.body) {
            Ok(events) => events,
            Err(e) => {
                problems.push(format!("{e:#}"));
                Events::default()
            }
        };
        if let Some(error) = events.error() {
            problems.push(format!(
                "the server answered with a JSON-RPC error: {error}"
            ));
        }
        (events, problems)
    }

    /// `stream`, with a FAIL line for each thing that went wrong.
    pub fn say(&self, report: &mut Report, message: &Value) -> Result<Events> {
        let (events, problems) = self.stream(message)?;
        for problem in problems {
            report.bad(format!("SendStreamingMessage: {problem}"));
        }
        Ok(events)
    }
}

/// The curl of a request, without its address: a POST when there is a body. `headers` go to its standard input. A loopback
/// address never goes through a proxy.
fn curl(
    work: &TempDir,
    url: &str,
    headers: &str,
    body: Option<&Value>,
    timeout: u64,
) -> Result<Cmd> {
    let mut cmd = Cmd::new("curl")
        .args(["-sSN", "--max-time", &timeout.to_string(), "-H", "@-"])
        .stdin_text(headers);
    if url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost") {
        cmd = cmd.args(["--noproxy", "*"]);
    }
    if let Some(body) = body {
        let file = work.path().join("request");
        std::fs::write(&file, body.to_string()).context("write a scratch file")?;
        let data = format!("@{}", file.display());
        cmd = cmd.args(["-X", "POST", "--data-binary", &data]);
    }
    Ok(cmd)
}

/// Why curl brought back no whole answer.
fn broken(out: &Captured, timeout: u64) -> Option<String> {
    match out.code {
        Some(0) => None,
        Some(28) => Some(format!("no end within {timeout}s")),
        _ => Some(out.stderr.trim().into()),
    }
}

/// One request, and its whole answer.
pub fn fetch(
    work: &TempDir,
    url: &str,
    headers: &str,
    body: Option<&Value>,
    timeout: u64,
) -> Result<Answer> {
    let file = work.path().join("answer");
    std::fs::write(&file, "").context("write a scratch file")?;
    let curl = curl(work, url, headers, body, timeout)?;
    let out = curl
        .args(["-w", "%{http_code}", "-o"])
        .arg(&file)
        .arg(url)
        .capture()?;
    let body = std::fs::read(&file).context("read a scratch file")?;
    Ok(Answer {
        code: out.stdout.trim().parse().unwrap_or(0),
        body: String::from_utf8_lossy(&body).into_owned(),
        broken: broken(&out, timeout),
    })
}

/// The entry of an extension on a card.
pub fn extension<'a>(card: &'a Value, uri: &str) -> Option<&'a Value> {
    let all = card["capabilities"]["extensions"].as_array()?;
    all.iter().find(|e| e["uri"] == uri)
}

/// One line for each extension the card must list.
pub fn check_extensions(report: &mut Report, card: &Value, uris: &[&str]) {
    for uri in uris {
        report.check(
            extension(card, uri).is_some(),
            format!("the card lists {uri}"),
            format!("the card does not list {uri}"),
        );
    }
}

/// The public card, which must have this name.
pub fn check_card(report: &mut Report, agent: &Agent, name: &str) -> Result<Value> {
    let answer = agent.card()?;
    let card = answer.json();
    report.check(
        answer.code == 200 && card["name"] == name,
        format!("the agent card is public and names the agent {name}"),
        format!(
            "agent card: status {}, name {}, want {name}",
            answer.code, card["name"]
        ),
    );
    Ok(card)
}

/// One line for the state the task stopped in.
pub fn check_state(report: &mut Report, events: &Events, want: &str) {
    let state = events.last_state();
    let words = match state {
        Some(state) if state != want => format!(": {}", head(&events.words(state), 600)),
        _ => String::new(),
    };
    report.check(
        state == Some(want),
        format!("the task ended {want}"),
        format!(
            "the task ended {}, want {want}{words}",
            state.unwrap_or("with no state")
        ),
    );
}

/// One line for words that must be in a text.
pub fn check_says(report: &mut Report, what: &str, text: &str, want: &str) {
    report.check(
        text.contains(want),
        format!("{what} says \"{want}\""),
        format!("{what} does not say \"{want}\": {text}"),
    );
}

/// The JSON-RPC responses of one or more streams, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Events(pub Vec<Value>);

impl Events {
    /// The `data:` lines of a stream. A refusal before the stream starts is one plain JSON object.
    pub fn parse(body: &str) -> Result<Self> {
        let lines: Vec<_> = body
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .collect();
        if lines.is_empty() {
            return Ok(Self(serde_json::from_str(body).into_iter().collect()));
        }
        let parse = |line: &&str| {
            serde_json::from_str(line)
                .with_context(|| format!("an event is not JSON: {}", head(line, 200)))
        };
        lines.iter().map(parse).collect::<Result<_>>().map(Self)
    }

    /// These events, then `more`.
    pub fn and(&self, more: &Events) -> Events {
        Events([&self.0[..], &more.0[..]].concat())
    }

    pub fn error(&self) -> Option<String> {
        let error = self.0.iter().map(|e| &e["error"]).find(|e| !e.is_null())?;
        Some(format!("{}: {}", error["code"], text(&error["message"])))
    }

    /// The status of an event: of an update, or of the task that opens the stream.
    pub fn status(event: &Value) -> Option<&Value> {
        let result = &event["result"];
        let both = [&result["statusUpdate"]["status"], &result["task"]["status"]];
        both.into_iter().find(|s| s["state"].is_string())
    }

    pub fn last_state(&self) -> Option<&str> {
        self.0.iter().filter_map(Self::status).next_back()?["state"].as_str()
    }

    /// The last status with this state.
    pub fn status_in(&self, state: &str) -> Option<&Value> {
        let mut all = self.0.iter().filter_map(Self::status);
        all.rfind(|s| s["state"] == state)
    }

    /// The words of the last status with this state.
    pub fn words(&self, state: &str) -> String {
        self.status_in(state).map(words_of).unwrap_or_default()
    }

    fn first_id(&self, of_task: &str, of_update: &str) -> Option<&str> {
        self.0.iter().find_map(|e| {
            let result = &e["result"];
            result["task"][of_task]
                .as_str()
                .or_else(|| result["statusUpdate"][of_update].as_str())
                .or_else(|| result["artifactUpdate"][of_update].as_str())
        })
    }

    pub fn task_id(&self) -> Result<&str> {
        self.first_id("id", "taskId")
            .context("the stream does not say which task it is")
    }

    pub fn context_id(&self) -> Option<&str> {
        self.first_id("contextId", "contextId")
    }

    /// The artifacts: as updates, and in the opening task, which carries what the run made before the stream attached.
    pub fn artifacts(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().flat_map(|e| {
            let update = &e["result"]["artifactUpdate"]["artifact"];
            let opening = e["result"]["task"]["artifacts"].as_array();
            let update = update.is_object().then_some(update);
            update.into_iter().chain(opening.into_iter().flatten())
        })
    }

    /// The names of the artifacts, each once. The `reply` chunks are the words of an answer as they are written, not
    /// something a tool made.
    pub fn artifact_names(&self) -> Vec<&str> {
        let mut names: Vec<_> = self.artifacts().map(|a| text(&a["name"])).collect();
        names.retain(|n| *n != "reply");
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The first data part of the last artifact with this name.
    pub fn artifact_data(&self, name: &str) -> &Value {
        let named = self.artifacts().filter(|a| a["name"] == name).last();
        named.map_or(&Value::Null, |a| &a["parts"][0]["data"])
    }

    /// Every line of every text (`text`, or the `intro` of a question set) in the stream.
    pub fn lines(&self) -> Vec<&str> {
        fn walk<'a>(value: &'a Value, lines: &mut Vec<&'a str>) {
            match value {
                Value::Array(all) => all.iter().for_each(|v| walk(v, lines)),
                Value::Object(members) => members.iter().for_each(|(name, v)| match v {
                    Value::String(s) if name == "text" || name == "intro" => {
                        lines.extend(s.lines())
                    }
                    _ => walk(v, lines),
                }),
                _ => {}
            }
        }
        let mut lines = Vec::new();
        self.0.iter().for_each(|e| walk(e, &mut lines));
        lines
    }

    /// The status updates that carry something under this extension, on the update or on its message, with what they carry.
    pub fn reports(&self, uri: &str) -> Vec<(&Value, &Value)> {
        let updates = self.0.iter().map(|e| &e["result"]["statusUpdate"]);
        let both =
            updates.flat_map(|u| [u, &u["status"]["message"]].map(|on| (u, &on["metadata"][uri])));
        both.filter(|(_, report)| !report.is_null()).collect()
    }
}

/// The texts of a status, joined.
pub fn words_of(status: &Value) -> String {
    let parts = status["message"]["parts"].as_array();
    let texts = parts
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str());
    texts.collect::<Vec<_>>().join(" ")
}

/// A string, or nothing.
pub fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sse(events: &[Value]) -> String {
        events.iter().map(|e| format!("data: {e}\n\n")).collect()
    }

    fn sample() -> Events {
        Events::parse(&sse(&[
            json!({"result": {"task": {"id": "t1", "contextId": "c1", "status": {"state": "TASK_STATE_WORKING"},
                "history": [{"parts": [{"text": "I'm Cody"}]}],
                "artifacts": [{"name": "early", "parts": [{"data": {"a": 1}}]}]}}}),
            json!({"result": {"artifactUpdate": {"taskId": "t1", "artifact": {"name": "reply"}}}}),
            json!({"result": {"statusUpdate": {"taskId": "t1", "metadata": {"u": {"call": "1"}}, "status": {
                "state": "TASK_STATE_WORKING"}}}}),
            json!({"result": {"statusUpdate": {"taskId": "t1", "status": {"state": COMPLETED,
                "message": {"parts": [{"text": "one\ntwo"}, {"data": {"intro": "three"}}, {"text": "four"}]}}}}}),
        ]))
        .unwrap()
    }

    #[test]
    fn a_stream_says_its_states_words_and_ids() {
        let events = sample();
        assert_eq!(events.last_state(), Some(COMPLETED));
        assert_eq!(events.words(COMPLETED), "one\ntwo four");
        assert_eq!(events.words("TASK_STATE_FAILED"), "");
        assert_eq!(events.task_id().unwrap(), "t1");
        assert_eq!(events.context_id(), Some("c1"));
        assert_eq!(events.reports("u").len(), 1);
    }

    #[test]
    fn an_artifact_of_the_opening_task_counts_and_the_words_of_an_answer_do_not() {
        let events = sample();
        assert_eq!(events.artifact_names(), ["early"]);
        assert_eq!(events.artifact_data("early")["a"], 1);
        assert!(events.artifact_data("late").is_null());
    }

    #[test]
    fn the_lines_of_every_text_are_found() {
        let events = sample();
        let mut lines = events.lines();
        lines.sort_unstable();
        assert_eq!(lines, ["I'm Cody", "four", "one", "three", "two"]);
    }

    #[test]
    fn a_refusal_without_a_stream_is_read() {
        let events = Events::parse(r#"{"error": {"code": -32602, "message": "no"}}"#).unwrap();
        assert_eq!(events.error().unwrap(), "-32602: no");
        assert_eq!(Events::parse("not json").unwrap(), Events::default());
    }

    #[test]
    fn a_broken_event_is_an_error() {
        assert!(Events::parse("data: {\"result\"").is_err());
    }

    #[test]
    fn a_token_is_not_on_the_command_line() {
        let agent = Agent::new("http://127.0.0.1:1/", "secret", 1)
            .unwrap()
            .activating(&["a", "b"]);
        assert_eq!(agent.url, "http://127.0.0.1:1");
        let headers = agent.headers();
        assert!(headers.contains("Bearer secret\n") && headers.contains("A2A-Extensions: a, b\n"));
        let answer = agent.card().unwrap();
        assert!(
            answer.problem().unwrap().starts_with("curl: "),
            "{:?}",
            answer.broken
        );
    }
}
