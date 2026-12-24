//! `cargo xtask dev chat`: what you type is an A2A message. The agent's steps are printed as they come, and its answer
//! when the task stops.
//!
//! A task that asks something gets your next line as its answer. A finished task is continued by a new one in the same
//! conversation (`referenceTaskIds`), so the agent keeps the context. `/new` starts another conversation, `/quit` or
//! Ctrl-D leaves.
//!
//! Variables: `AGENT_PORT` (8084, when no address is given), `TOKEN` (dev-token), `TIMEOUT` (600).

use std::io::{BufRead, Write};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::a2a::{
    Agent, COMPLETED, Events, INPUT_REQUIRED, address, message, seconds, text, words_of,
};
use crate::util::env_or;

/// Where the conversation stands.
#[derive(Default)]
struct Conversation {
    context: Option<String>,
    task: Option<String>,
    /// The task waits for an answer.
    asked: bool,
}

impl Conversation {
    /// The next message: the answer to a task that asked, or a new task that refers to the last one.
    fn message(&self, line: &str) -> Value {
        let mut message = message("chat", line);
        if let Some(context) = &self.context {
            message["contextId"] = json!(context);
        }
        match &self.task {
            Some(task) if self.asked => message["taskId"] = json!(task),
            Some(task) => message["referenceTaskIds"] = json!([task]),
            None => {}
        }
        message
    }

    fn read(&mut self, events: &Events) {
        self.context = events
            .context_id()
            .map(String::from)
            .or(self.context.take());
        self.task = events.task_id().ok().map(String::from).or(self.task.take());
        self.asked = events.last_state() == Some(INPUT_REQUIRED);
    }
}

pub fn run(url: Option<String>, line: Option<String>) -> Result<()> {
    let url = url.unwrap_or_else(|| address("", "AGENT_PORT", "8084"));
    let agent = Agent::new(
        &url,
        &env_or("TOKEN", "dev-token"),
        seconds("TIMEOUT", 600)?,
    )?;
    let card = agent.card()?;
    if let Some(problem) = card.problem() {
        bail!("no agent card at {url} (is the agent running?): {problem}");
    }
    let card = card.json();
    let name = card["name"].as_str().unwrap_or("agent");
    let mut conversation = Conversation::default();
    if let Some(line) = line {
        return send(&agent, name, &mut conversation, &line);
    }

    println!("Chatting with {name} at {url}. /new starts a new conversation, /quit leaves.");
    let mut lines = std::io::stdin().lock().lines();
    loop {
        print!("you: ");
        std::io::stdout().flush()?;
        let Some(line) = lines.next().transpose().context("read what you typed")? else {
            println!();
            return Ok(());
        };
        match line.as_str() {
            "" => {}
            "/quit" => return Ok(()),
            "/new" => {
                conversation = Conversation::default();
                println!("(new conversation)");
            }
            // One that failed does not end the chat.
            _ => {
                if let Err(e) = send(&agent, name, &mut conversation, &line) {
                    println!("({e:#})\n");
                }
            }
        }
    }
}

fn send(agent: &Agent, name: &str, conversation: &mut Conversation, line: &str) -> Result<()> {
    let (events, problems) = agent.follow(&conversation.message(line), |event| {
        if let Some(step) = step(event) {
            println!("  · {step}");
        }
    })?;
    if !problems.is_empty() {
        bail!("no answer: {}", problems.join("; "));
    }
    conversation.read(&events);
    let status = events.0.iter().filter_map(Events::status).next_back();
    let status = status.context("the stream ended without a state")?;
    println!("\n{name}: {}", words_of(status));
    match text(&status["state"]) {
        COMPLETED => {}
        INPUT_REQUIRED => println!("  (waiting for your answer)"),
        other => println!("  ({other})"),
    }
    println!();
    Ok(())
}

/// What a working task does: the first line of a status with words, or an artifact.
fn step(event: &Value) -> Option<String> {
    let result = &event["result"];
    if let Some(artifact) = result["artifactUpdate"].as_object() {
        let name = artifact["artifact"]["name"].as_str().unwrap_or("?");
        return Some(format!("artifact: {name}"));
    }
    let status = &result["statusUpdate"]["status"];
    let words = words_of(status);
    let line = words.lines().next().filter(|l| !l.is_empty())?;
    (status["state"] == "TASK_STATE_WORKING").then(|| line.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stopped(state: &str) -> Events {
        Events(vec![json!({"result": {"statusUpdate": {
            "taskId": "t", "contextId": "c", "status": {"state": state}}}})])
    }

    #[test]
    fn an_answer_goes_to_the_task_that_asked_and_a_new_task_refers_to_the_last() {
        let mut conversation = Conversation::default();
        let first = conversation.message("hi");
        assert!(first["contextId"].is_null() && first["taskId"].is_null());
        conversation.read(&stopped(INPUT_REQUIRED));
        let answer = conversation.message("yes");
        assert!(answer["contextId"] == "c" && answer["taskId"] == "t");
        conversation.read(&stopped(COMPLETED));
        let next = conversation.message("more");
        assert!(next["taskId"].is_null() && next["referenceTaskIds"] == json!(["t"]));
    }

    #[test]
    fn a_step_is_the_first_line_of_a_working_status() {
        let status = |state: &str| json!({"result": {"statusUpdate": {"status": {"state": state, "message": {"parts": [{"text": "a\nb"}]}}}}});
        assert_eq!(step(&status("TASK_STATE_WORKING")).unwrap(), "a");
        assert_eq!(step(&status(COMPLETED)), None);
        let artifact = json!({"result": {"artifactUpdate": {"artifact": {"name": "branch"}}}});
        assert_eq!(step(&artifact).unwrap(), "artifact: branch");
    }
}
