//! The sources of an answer: the links it cites that a tool gave the run.
//!
//! A link is a source only when both hold: it stands in the final answer, and a tool's result (or
//! the address a tool opened) in the run's history has it too. A link the model wrote from memory,
//! or one only the person sent, is not one. The run's output names them under
//! [`adam_runtime::OUTPUT_SOURCES`], and the A2A server tells them to a client as the `sources` artifact.
//!
//! Pure: read from the history a replay holds too, so a replay finds the same sources. A title and
//! a snippet are a page's words: untrusted text, bounded here and scrubbed by the caller.

use std::collections::HashMap;

use adam_model::Message;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The most sources an answer names.
pub const MAX_SOURCES: usize = 20;
/// The longest link that is a source, in bytes.
const MAX_LINK_BYTES: usize = 2048;
/// The longest title, in bytes; a longer one is cut.
const MAX_TITLE_BYTES: usize = 300;
/// The longest snippet, in bytes; a longer one is cut.
const MAX_SNIPPET_BYTES: usize = 500;
/// The links kept from the turns a compaction removed: at most this many, and this many bytes.
const MAX_SEEN: usize = 200;
const MAX_SEEN_BYTES: usize = 64 * 1024;

/// One source of an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// An `https` link, as the answer writes it.
    pub url: String,
    /// The page's title, when a tool or the answer named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The words a search gave for the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

impl Source {
    fn bytes(&self) -> usize {
        self.url.len()
            + self.title.as_deref().map_or(0, str::len)
            + self.snippet.as_deref().map_or(0, str::len)
    }
}

/// A link in a text, and the words that name it there.
struct Link<'a> {
    url: &'a str,
    label: Option<&'a str>,
}

/// Whether `c` ends a link in running text. The brackets that a link may hold are not here.
fn ends_link(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '<' | '>'
                | '"'
                | '`'
                | '\\'
                | '|'
                | '。'
                | '，'
                | '、'
                | '；'
                | '」'
                | '』'
                | '》'
                | '）'
                | '】'
                | '”'
                | '’'
        )
}

/// The `https` links of `text`, each cut where running text or Markdown ends it: at a space, a quote
/// or a bracket that was not opened inside the link, and without the punctuation of the sentence.
fn links(text: &str) -> Vec<Link<'_>> {
    const SCHEME: &str = "https://";
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(SCHEME).map(|i| from + i) {
        let rest = &text[at..];
        let (mut round, mut square) = (0_i32, 0_i32);
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            match c {
                '(' => round += 1,
                ')' => round -= 1,
                '[' => square += 1,
                ']' => square -= 1,
                _ => {}
            }
            if ends_link(c) || round < 0 || square < 0 {
                end = i;
                break;
            }
        }
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '_', '~']);
        from = at + end.max(SCHEME.len());
        if is_link(url) {
            found.push(Link {
                url,
                label: label_before(&text[..at]),
            });
        }
    }
    found
}

/// The label of a Markdown link whose address begins where `before` ends: `[label](`.
fn label_before(before: &str) -> Option<&str> {
    let inside = before.strip_suffix('<').unwrap_or(before);
    let inside = inside.strip_suffix("](")?;
    let line = &inside[inside.rfind('\n').map_or(0, |i| i + 1)..];
    let mut depth = 0;
    for (i, c) in line.char_indices().rev() {
        match c {
            ']' => depth += 1,
            '[' if depth == 0 => return Some(&line[i + 1..]),
            '[' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Whether `url` may be shown as a source: `https`, a host, no user information, within bounds.
fn is_link(url: &str) -> bool {
    let host = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next());
    url.len() <= MAX_LINK_BYTES
        && host.is_some_and(|h| !h.is_empty() && !h.contains('@'))
        && !url.chars().any(ends_link)
}

/// What two spellings of one page share: no fragment, no final slash, the host in lower case.
fn key(url: &str) -> String {
    let page = url.split('#').next().unwrap_or(url).trim_end_matches('/');
    let rest = page.strip_prefix("https://").unwrap_or(page);
    let host = rest.find(['/', '?']).unwrap_or(rest.len());
    format!("{}{}", rest[..host].to_ascii_lowercase(), &rest[host..])
}

/// `text` on one line, cut at `max` bytes; none when nothing is left.
fn words(text: &str, max: usize) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = line.len().min(max);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let cut = line[..end].trim_end();
    (!cut.is_empty()).then(|| cut.to_owned())
}

/// A label that names a page: not a number of a footnote, not the link again.
fn names_a_page(label: &str) -> bool {
    label.chars().any(char::is_alphabetic) && !label.contains("https://")
}

/// The pages the tools of a run gave it.
#[derive(Default)]
struct Pages {
    /// By [`key`]; `None` keeps every page, `Some` only the ones the answer cites.
    wanted: Option<Vec<String>>,
    found: HashMap<String, Source>,
    order: Vec<String>,
}

impl Pages {
    fn note(&mut self, url: &str, title: Option<&str>, snippet: Option<&str>) {
        let key = key(url);
        if self.wanted.as_ref().is_some_and(|w| !w.contains(&key)) {
            return;
        }
        let page = self.found.entry(key.clone()).or_insert_with(|| {
            self.order.push(key);
            Source {
                url: url.to_owned(),
                title: None,
                snippet: None,
            }
        });
        if page.title.is_none() {
            page.title = title
                .filter(|t| names_a_page(t))
                .and_then(|t| words(t, MAX_TITLE_BYTES));
        }
        if page.snippet.is_none() {
            page.snippet = snippet.and_then(|s| words(s, MAX_SNIPPET_BYTES));
        }
    }

    /// A tool's result: JSON (an object with a link names its title and its snippet), else text.
    fn read_result(&mut self, content: &str) {
        if !content.contains("https:") {
            return;
        }
        match serde_json::from_str::<Value>(content) {
            Ok(value @ (Value::Object(_) | Value::Array(_))) => self.read_json(&value),
            _ => self.read_text(content),
        }
    }

    fn read_json(&mut self, value: &Value) {
        match value {
            Value::String(text) => self.read_text(text),
            Value::Array(items) => items.iter().for_each(|item| self.read_json(item)),
            Value::Object(map) => {
                let text = |names: &[&str]| {
                    names
                        .iter()
                        .find_map(|n| map.get(*n).and_then(Value::as_str))
                };
                if let Some(url) = text(&["url", "link", "href", "uri"]).filter(|u| is_link(u)) {
                    self.note(
                        url,
                        text(&["title", "name"]),
                        text(&["snippet", "description", "summary", "excerpt"]),
                    );
                }
                map.values().for_each(|item| self.read_json(item));
            }
            _ => {}
        }
    }

    /// Text: a link in it, named by the `Title:` line of its paragraph or by its Markdown label.
    fn read_text(&mut self, text: &str) {
        let mut title = None;
        for line in text.lines() {
            if line.trim().is_empty() {
                title = None;
                continue;
            }
            if let Some((name, value)) = line.split_once(':')
                && name
                    .trim()
                    .trim_matches(['*', '#', ' '])
                    .eq_ignore_ascii_case("title")
            {
                title = Some(value.trim_matches(['*', ' ']));
            }
            for link in links(line) {
                self.note(link.url, link.label.or(title), None);
            }
        }
    }

    /// The history: every result that is no error, and the address each such call opened.
    fn read_history(&mut self, messages: &[Message]) {
        let mut opened: HashMap<&str, Vec<&str>> = HashMap::new();
        for message in messages {
            match message {
                Message::Assistant { tool_calls, .. } => {
                    for call in tool_calls {
                        let addresses: Vec<&str> = call
                            .arguments
                            .as_object()
                            .into_iter()
                            .flat_map(|args| ["url", "uri"].map(|name| args.get(name)))
                            .filter_map(|value| value.and_then(Value::as_str))
                            .filter(|url| is_link(url))
                            .collect();
                        if !addresses.is_empty() {
                            opened.insert(&call.id, addresses);
                        }
                    }
                }
                Message::Tool {
                    call_id,
                    content,
                    is_error: false,
                    ..
                } => {
                    for url in opened.remove(call_id.as_str()).unwrap_or_default() {
                        self.note(url, None, None);
                    }
                    self.read_result(content);
                }
                _ => {}
            }
        }
    }
}

/// The sources of `answer`: the links it cites that `messages` (the run's history) or `seen` (what a
/// compaction kept of the turns it removed, [`remember`]) got from a tool.
pub(crate) fn sources_of(answer: &str, messages: &[Message], seen: &[Source]) -> Vec<Source> {
    let cited = links(answer);
    if cited.is_empty() {
        return Vec::new();
    }
    let mut pages = Pages {
        wanted: Some(cited.iter().map(|link| key(link.url)).collect()),
        ..Pages::default()
    };
    for page in seen {
        pages.note(&page.url, page.title.as_deref(), page.snippet.as_deref());
    }
    pages.read_history(messages);
    let mut sources: Vec<Source> = Vec::new();
    for link in cited {
        // Taken out, so a page cited twice is one source.
        let Some(mut page) = pages.found.remove(&key(link.url)) else {
            continue;
        };
        page.url = link.url.to_owned();
        if page.title.is_none() {
            page.title = link
                .label
                .filter(|label| names_a_page(label))
                .and_then(|label| words(label, MAX_TITLE_BYTES));
        }
        sources.push(page);
        if sources.len() == MAX_SOURCES {
            break;
        }
    }
    sources
}

/// Keep in `seen` the links of the turns a compaction removes, so that an answer written after it
/// can still name them. The newest are kept, within bounds.
pub(crate) fn remember(seen: &mut Vec<Source>, removed: &[Message]) {
    let mut pages = Pages::default();
    for page in seen.iter() {
        pages.note(&page.url, page.title.as_deref(), page.snippet.as_deref());
    }
    pages.read_history(removed);
    let mut bytes = 0;
    let mut kept: Vec<Source> = pages
        .order
        .iter()
        .rev()
        .filter_map(|key| pages.found.remove(key))
        .take(MAX_SEEN)
        .take_while(|page| {
            bytes += page.bytes();
            bytes <= MAX_SEEN_BYTES
        })
        .collect();
    kept.reverse();
    *seen = kept;
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_model::ToolCall;
    use serde_json::json;

    fn turn(id: &str, args: Value, result: &str, is_error: bool) -> Vec<Message> {
        let result = if is_error {
            Message::tool_error(id, result)
        } else {
            Message::tool_result(id, result)
        };
        vec![
            Message::Assistant {
                content: Vec::new(),
                tool_calls: vec![ToolCall::new(id, "search", args)],
                reasoning: None,
                provider: None,
                extra_content: None,
            },
            result,
        ]
    }

    fn urls(sources: &[Source]) -> Vec<&str> {
        sources.iter().map(|s| s.url.as_str()).collect()
    }

    #[test]
    fn a_link_is_cut_where_the_text_or_the_markdown_ends_it() {
        let of =
            |text: &str| -> Vec<String> { links(text).iter().map(|l| l.url.to_owned()).collect() };
        assert_eq!(of("See https://a.example/x."), ["https://a.example/x"]);
        assert_eq!(
            of("[a](https://a.example/x),[b](https://b.example/y \"B\")"),
            ["https://a.example/x", "https://b.example/y"]
        );
        assert_eq!(
            of("(https://en.example/Rust_(language))"),
            ["https://en.example/Rust_(language)"]
        );
        assert_eq!(
            of("**https://a.example/**, <https://b.example>"),
            ["https://a.example/", "https://b.example"]
        );
        assert_eq!(of("見る https://a.example/x。次"), ["https://a.example/x"]);
        // Not a page a person may be sent to.
        for text in ["http://a.example", "https://", "https://me:pw@a.example/x"] {
            assert!(of(text).is_empty(), "{text}");
        }
        assert!(of(&format!("https://a.example/{}", "x".repeat(3000))).is_empty());
    }

    #[test]
    fn a_source_is_cited_and_came_from_a_tool() {
        let found = json!({"results": [
            {"url": "https://a.example/one", "title": "One", "snippet": "first\n words"},
            {"url": "https://b.example/unused", "title": "Unused"},
        ]});
        let mut history = vec![Message::user_text("compare https://mine.example/page")];
        history.extend(turn("c1", json!({"q": "x"}), &found.to_string(), false));
        let answer = "By [this page](https://A.example/one/#part), https://memory.example/x and \
                      https://mine.example/page. Again: https://a.example/one";
        assert_eq!(
            sources_of(answer, &history, &[]),
            [Source {
                url: "https://A.example/one/#part".into(),
                title: Some("One".into()),
                snippet: Some("first words".into()),
            }]
        );
        assert!(sources_of("no link at all", &history, &[]).is_empty());
    }

    #[test]
    fn an_address_a_call_opened_is_a_source_and_a_failed_call_gives_none() {
        let page = json!({"url": "https://a.example/doc"});
        let answer = "As [the guide](https://a.example/doc) says [1](https://b.example/n).";
        let opened = turn("c1", page.clone(), "the text of the page", false);
        let sources = sources_of(answer, &opened, &[]);
        assert_eq!(urls(&sources), ["https://a.example/doc"]);
        assert_eq!(sources[0].title.as_deref(), Some("the guide"));
        let failed = turn("c1", page, "404 https://a.example/doc", true);
        assert!(sources_of(answer, &failed, &[]).is_empty());
        // A number is no title.
        let listed = turn("c1", json!({}), "see https://b.example/n", false);
        assert_eq!(sources_of(answer, &listed, &[])[0].title, None);
    }

    #[test]
    fn a_text_result_names_a_page_by_its_title_line_or_its_label() {
        let text = "Title: First page\nURL: https://a.example/1\n\nhttps://a.example/2\n\n\
                    1. [Third page](https://a.example/3)";
        let history = turn("c1", json!({}), text, false);
        let answer = "https://a.example/1 https://a.example/2 https://a.example/3";
        let titles: Vec<_> = sources_of(answer, &history, &[])
            .into_iter()
            .map(|s| s.title)
            .collect();
        assert_eq!(
            titles,
            [Some("First page".into()), None, Some("Third page".into())]
        );
    }

    #[test]
    fn at_most_twenty_sources_with_short_words() {
        let items: Vec<Value> = (0..30)
            .map(|i| {
                json!({"link": format!("https://a.example/{i}"), "title": "é".repeat(400),
                       "description": "d".repeat(900)})
            })
            .collect();
        let history = turn("c1", json!({}), &json!(items).to_string(), false);
        let answer: String = (0..30).map(|i| format!("https://a.example/{i} ")).collect();
        let sources = sources_of(&answer, &history, &[]);
        assert_eq!(sources.len(), MAX_SOURCES);
        assert_eq!(sources[0].title.as_deref().map(str::len), Some(300));
        assert_eq!(sources[0].snippet.as_deref().map(str::len), Some(500));
    }

    #[test]
    fn the_links_of_removed_turns_are_kept_within_bounds_newest_first_to_stay() {
        let mut seen = Vec::new();
        let old = json!([{"url": "https://a.example/old", "title": "Old"}]).to_string();
        remember(&mut seen, &turn("c1", json!({}), &old, false));
        assert_eq!(
            sources_of("https://a.example/old", &[], &seen)[0]
                .title
                .as_deref(),
            Some("Old")
        );
        let many: String = (0..500)
            .map(|i| format!("https://b.example/{i}\n"))
            .collect();
        remember(&mut seen, &turn("c2", json!({}), &many, false));
        assert_eq!(seen.len(), MAX_SEEN);
        assert_eq!(seen[MAX_SEEN - 1].url, "https://b.example/499");
    }
}
