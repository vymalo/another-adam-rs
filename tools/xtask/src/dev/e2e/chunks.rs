//! An answer sent as it is written (`text-stream/v1`): `reply` chunks that add up to the text of a status.

use serde_json::Value;

use super::super::a2a::{Events, text, uri, words_of};
use crate::util::Report;

/// The chunks came before the last status with `state`, each begins where the one before ended (in UTF-8 bytes), only
/// the last ends the stream, and the status has their text and names their stream.
pub fn check(report: &mut Report, events: &Events, state: &str) {
    let of_reply = |e: &Value| e["result"]["artifactUpdate"]["artifact"]["name"] == "reply";
    let chunks: Vec<_> = events.0.iter().filter(|e| of_reply(e)).collect();
    let chunks: Vec<_> = chunks
        .iter()
        .map(|e| &e["result"]["artifactUpdate"])
        .collect();
    let n = chunks.len();
    report.check(
        n >= 2,
        format!("the answer arrived as {n} chunks"),
        format!("the answer arrived as {n} chunk(s), want at least 2"),
    );

    let status = events.status_in(state).unwrap_or(&Value::Null);
    let said = words_of(status);
    let words = |chunk: &&Value| text(&chunk["artifact"]["parts"][0]["text"]).to_string();
    let joined: String = chunks.iter().map(words).collect();
    report.check(
        !said.is_empty() && joined == said,
        "the chunks add up to the text of the status",
        format!("the chunks say '{joined}', the status says '{said}'"),
    );

    let mut at = 0;
    let mut astray = 0;
    for chunk in &chunks {
        let offset = chunk["artifact"]["metadata"][uri::TEXT_STREAM]["offset"].as_f64();
        astray += usize::from(offset != Some(at as f64));
        at += words(chunk).len();
    }
    report.check(
        astray == 0,
        "every chunk begins where the one before ended",
        format!("{astray} chunk(s) do not begin where the one before ended"),
    );
    let ends: Vec<_> = (0..n).filter(|i| chunks[*i]["lastChunk"] == true).collect();
    report.check(
        n > 0 && ends == [n - 1],
        "only the last chunk ends the stream",
        format!("of {n} chunks, these end the stream: {ends:?}"),
    );

    let stream = &chunks.first().unwrap_or(&&Value::Null)["artifact"]["artifactId"];
    let named = &status["message"]["metadata"][uri::TEXT_STREAM]["streamId"];
    report.check(
        stream.is_string() && stream == named,
        "the status names the stream of the chunks",
        format!("the stream of the chunks is {stream}, the status names {named}"),
    );
    let last_chunk = events.0.iter().rposition(of_reply);
    let of_state = |e: &Value| Events::status(e).is_some_and(|s| s["state"] == state);
    report.check(
        last_chunk.is_some() && last_chunk < events.0.iter().rposition(of_state),
        "the chunks came before the status",
        "a chunk came after the status",
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::super::a2a::COMPLETED;
    use super::*;

    fn chunk(offset: usize, words: &str, last: bool) -> Value {
        json!({"result": {"artifactUpdate": {"lastChunk": last, "artifact": {"name": "reply", "artifactId": "s1",
            "parts": [{"text": words}], "metadata": {uri::TEXT_STREAM: {"offset": offset as f64}}}}}})
    }

    fn end(words: &str) -> Value {
        json!({"result": {"statusUpdate": {"status": {"state": COMPLETED, "message": {
            "parts": [{"text": words}], "metadata": {uri::TEXT_STREAM: {"streamId": "s1"}}}}}}})
    }

    fn passes(events: Vec<Value>) -> bool {
        let mut report = Report::default();
        check(&mut report, &Events(events), COMPLETED);
        !report.failed()
    }

    #[test]
    fn whole_chunks_pass_and_offsets_count_bytes() {
        assert!(passes(vec![
            chunk(0, "é", false),
            chunk(2, "b", true),
            end("éb")
        ]));
    }

    #[test]
    fn each_fault_fails() {
        let good = || vec![chunk(0, "a", false), chunk(1, "b", true), end("ab")];
        assert!(passes(good()));
        assert!(!passes(vec![]));
        assert!(!passes(vec![chunk(0, "ab", true), end("ab")]));
        assert!(!passes(vec![
            chunk(0, "a", false),
            chunk(1, "b", true),
            end("abc")
        ]));
        assert!(!passes(vec![
            chunk(0, "a", false),
            chunk(2, "b", true),
            end("ab")
        ]));
        assert!(!passes(vec![
            chunk(0, "a", true),
            chunk(1, "b", true),
            end("ab")
        ]));
        assert!(!passes(vec![
            chunk(0, "a", false),
            end("ab"),
            chunk(1, "b", true)
        ]));
        let mut other = good();
        other[2]["result"]["statusUpdate"]["status"]["message"]["metadata"] = json!({});
        assert!(!passes(other));
    }
}
