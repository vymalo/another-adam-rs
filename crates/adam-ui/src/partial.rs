//! JSON that is not whole yet: what can already be read of an object a model is still writing.
//!
//! Only what is certain is kept. A string or a number that has not ended is left out, and so is a
//! list of plain values that has not ended (half a series is another series). A list of objects is
//! kept as far as it goes, so a table has the rows that were written and a set of cards the cards.

use serde_json::{Map, Value};

/// How deep the text may nest: deeper is not read.
const MAX_DEPTH: usize = 48;

/// A value read from the text, and whether it had ended.
#[derive(Debug, PartialEq)]
pub(crate) struct Read {
    pub(crate) value: Value,
    pub(crate) whole: bool,
}

/// What `text`, the beginning of a JSON value, says so far. `None` when nothing is certain yet, or
/// when it is not JSON.
pub(crate) fn read(text: &str) -> Option<Read> {
    let mut reader = Reader { text, at: 0 };
    reader.value(0)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

/// Why a container stopped.
enum Next {
    Item,
    Closed,
    /// The text ended here.
    Cut,
    Broken,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        self.text.get(self.at..).unwrap_or_default()
    }

    fn peek(&mut self) -> Option<char> {
        let rest = self.rest();
        let trimmed = rest.trim_start_matches([' ', '\n', '\r', '\t']);
        let skipped = rest.len() - trimmed.len();
        let next = trimmed.chars().next();
        self.at += skipped;
        next
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.at += c.len_utf8();
        }
        found
    }

    fn value(&mut self, depth: usize) -> Option<Read> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            '{' => self.object(depth),
            '[' => self.array(depth),
            '"' => self.string().map(|text| Read {
                value: Value::String(text),
                whole: true,
            }),
            _ => {
                // A number that ends with the text may go on: `1` can become `12`.
                let rest = self.rest();
                let end = rest.find([',', '}', ']', ' ', '\n', '\r', '\t'])?;
                let value = serde_json::from_str(&rest[..end]).ok()?;
                self.at += end;
                Some(Read { value, whole: true })
            }
        }
    }

    /// The string that begins here, when it has ended.
    fn string(&mut self) -> Option<String> {
        let rest = self.rest();
        let mut escaped = false;
        let end = rest.char_indices().skip(1).find_map(|(i, c)| {
            let ends = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            ends.then_some(i + 1)
        })?;
        let text = serde_json::from_str(&rest[..end]).ok()?;
        self.at += end;
        Some(text)
    }

    /// What follows the opening of a container (`first`) or an entry of it.
    fn next(&mut self, first: bool, close: char) -> Next {
        match self.peek() {
            None => Next::Cut,
            Some(c) if c == close => {
                self.at += c.len_utf8();
                Next::Closed
            }
            Some(_) if first => Next::Item,
            Some(',') => {
                self.at += 1;
                if self.peek().is_none() {
                    Next::Cut
                } else {
                    Next::Item
                }
            }
            Some(_) => Next::Broken,
        }
    }

    fn object(&mut self, depth: usize) -> Option<Read> {
        self.at += 1;
        let mut members = Map::new();
        let mut first = true;
        let whole = loop {
            match self.next(first, '}') {
                Next::Closed => break true,
                Next::Cut => break false,
                Next::Broken => return None,
                Next::Item => {}
            }
            first = false;
            let Some(key) = self.string() else {
                break false;
            };
            if !self.eat(':') {
                break false;
            }
            let Some(read) = self.value(depth + 1) else {
                break false;
            };
            members.insert(key, read.value);
            if !read.whole {
                break false;
            }
        };
        (whole || !members.is_empty()).then_some(Read {
            value: Value::Object(members),
            whole,
        })
    }

    fn array(&mut self, depth: usize) -> Option<Read> {
        self.at += 1;
        let mut items = Vec::new();
        let mut first = true;
        let whole = loop {
            match self.next(first, ']') {
                Next::Closed => break true,
                Next::Cut => break false,
                Next::Broken => return None,
                Next::Item => {}
            }
            first = false;
            let Some(read) = self.value(depth + 1) else {
                break false;
            };
            items.push(read.value);
            if !read.whole {
                break false;
            }
        };
        let grows = !items.is_empty() && items.iter().all(Value::is_object);
        (whole || grows).then_some(Read {
            value: Value::Array(items),
            whole,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn so_far(text: &str) -> Option<Value> {
        read(text).map(|r| r.value)
    }

    #[test]
    fn a_whole_value_is_what_it_is() {
        let text = r#" {"a": [1, 2.5, "x\"y", null, true], "b": {"c": []}, "é": "\u00e9"} "#;
        assert_eq!(
            read(text),
            Some(Read {
                value: serde_json::from_str(text).unwrap(),
                whole: true
            })
        );
    }

    #[test]
    fn a_scalar_that_has_not_ended_is_left_out() {
        assert_eq!(so_far(r#"{"a": "x", "b": "hal"#), Some(json!({"a": "x"})));
        assert_eq!(so_far(r#"{"a": "x", "b": 12"#), Some(json!({"a": "x"})));
        assert_eq!(
            so_far(r#"{"a": "x", "b": 12,"#),
            Some(json!({"a": "x", "b": 12}))
        );
        assert_eq!(so_far(r#"{"a": "x\"#), None);
        assert_eq!(so_far(r#"{"a": tru"#), None);
    }

    #[test]
    fn a_list_of_objects_grows_and_a_list_of_values_waits() {
        assert_eq!(
            so_far(r#"{"rows": [{"n": 1}, {"n": 2, "m": "x"#),
            Some(json!({"rows": [{"n": 1}, {"n": 2}]}))
        );
        assert_eq!(
            so_far(r#"{"t": "x", "values": [1, 2, "#),
            Some(json!({"t": "x"}))
        );
        assert_eq!(so_far(r#"{"t": "x", "rows": [{"#), Some(json!({"t": "x"})));
    }

    #[test]
    fn every_beginning_of_a_value_reads_without_a_panic_and_never_as_whole() {
        let text = r#"{"title":"Été \"1\"","blocks":[{"component":"Table","rows":[{"a":-1.5e3,"b":null}]},{"component":"Tabs","tabs":[{"label":"🦀","child":{"component":"Text","text":"a\\"}}]}]}"#;
        for (end, _) in text.char_indices() {
            assert!(!read(&text[..end]).is_some_and(|r| r.whole), "{end}");
        }
        assert!(read(text).unwrap().whole);
    }

    #[test]
    fn what_is_not_json_or_nests_too_deep_is_nothing() {
        assert_eq!(so_far("hello, "), None);
        assert_eq!(so_far(r#"{"a" 1}"#), None);
        assert_eq!(so_far("!"), None);
        assert_eq!(so_far(&r#"{"a":"#.repeat(5000)), None);
    }
}
