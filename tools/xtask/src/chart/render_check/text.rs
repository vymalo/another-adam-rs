//! A piece of rendered YAML, asked line by line, the way the checks read it.

use regex::Regex;

/// Some lines of a render: a document, a container, the settings of one pod.
pub struct Text(String);

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether a line matches the pattern. A pattern never spans two lines.
    pub fn has(&self, pattern: &str) -> bool {
        self.count(pattern) > 0
    }

    /// Whether no line matches the pattern.
    pub fn lacks(&self, pattern: &str) -> bool {
        !self.has(pattern)
    }

    /// How many lines match the pattern.
    pub fn count(&self, pattern: &str) -> usize {
        self.grep(pattern).len()
    }

    /// The lines that match the pattern.
    pub fn grep(&self, pattern: &str) -> Vec<&str> {
        assert!(!pattern.contains('\n'), "a pattern is one line: {pattern}");
        let re = Regex::new(pattern).unwrap_or_else(|e| panic!("pattern {pattern}: {e}"));
        self.0.lines().filter(|l| re.is_match(l)).collect()
    }

    /// Whether the text is there, as written.
    pub fn contains(&self, text: &str) -> bool {
        self.0.contains(text)
    }

    /// Whether the text is nowhere, as written.
    pub fn lacks_text(&self, text: &str) -> bool {
        !self.contains(text)
    }

    /// Whether one whole line is exactly this.
    pub fn line(&self, line: &str) -> bool {
        self.0.lines().any(|l| l == line)
    }

    /// Each line that matches, with the `n` lines after it.
    pub fn after(&self, pattern: &str, n: usize) -> Text {
        let re = Regex::new(pattern).unwrap_or_else(|e| panic!("pattern {pattern}: {e}"));
        let mut left = 0;
        let mut out = String::new();
        for l in self.0.lines() {
            if re.is_match(l) {
                left = n + 1;
            }
            if left > 0 {
                left -= 1;
                out.push_str(l);
                out.push('\n');
            }
        }
        Text(out)
    }

    /// Whether the variable `name` has the literal `value`, on the line after its name.
    pub fn env_is(&self, name: &str, value: &str) -> bool {
        self.after(&format!("- name: {name}$"), 1)
            .contains(&format!("value: \"{value}\""))
    }

    /// The literal value of the variable `name` of a container; empty when it has none.
    pub fn env_value(&self, name: &str) -> String {
        self.of_item(name, "              value: ").replace('"', "")
    }

    /// The `mountPath` of the volume `volume` in a container; empty when it is not mounted.
    pub fn mount_path(&self, volume: &str) -> String {
        self.of_item(volume, "              mountPath: ")
    }

    /// The rest of the first line that starts with `prefix` below the list item `- name: name`.
    fn of_item(&self, name: &str, prefix: &str) -> String {
        let item = format!("            - name: {name}");
        let mut on = false;
        for l in self.0.lines() {
            if l.starts_with("            - name: ") {
                on = l == item;
            } else if on && let Some(rest) = l.strip_prefix(prefix) {
                return rest.to_string();
            }
        }
        String::new()
    }

    /// The names listed under a key (`env`, `volumeMounts`) of one container.
    pub fn names_under(&self, key: &str) -> Vec<&str> {
        let head = format!("          {key}:");
        let mut on = false;
        let mut names = Vec::new();
        for l in self.0.lines() {
            if l == head {
                on = true;
            } else if at_key(l, 10) {
                on = false;
            } else if on && let Some(name) = l.strip_prefix("            - name: ") {
                names.push(name);
            }
        }
        names
    }
}

/// Whether the line is a key (not a list item) at exactly this indentation.
pub fn at_key(line: &str, indent: usize) -> bool {
    line.len() > indent
        && line.as_bytes()[..indent].iter().all(|b| *b == b' ')
        && line.as_bytes()[indent].is_ascii_alphabetic()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTAINER: &str = "        - name: coder
          env:
            - name: A
              value: \"1\"
            - name: SECRET
              valueFrom:
                secretKeyRef:
                  name: s
            - name: B
              value: \"two\"
          volumeMounts:
            - name: work
              mountPath: /work
            - name: tmp
              mountPath: /tmp
";

    #[test]
    fn a_pattern_is_matched_line_by_line() {
        let t = Text::new("a: 1\nb: 2\nb: 3\n");
        assert!(t.has("^b: 2$") && t.lacks("^2") && t.count("^b") == 2);
        // `[^x]` must not run over the end of the line, as it would on the whole text.
        assert!(t.lacks("a[^x]*b"));
        assert!(t.contains("1\nb") && t.line("a: 1") && !t.line("a:"));
    }

    #[test]
    fn a_variable_is_read_with_its_own_value() {
        let t = Text::new(CONTAINER);
        assert_eq!(t.env_value("A"), "1");
        assert_eq!(t.env_value("B"), "two");
        assert_eq!(t.env_value("SECRET"), "", "a secret has no literal value");
        assert!(t.env_is("B", "two") && !t.env_is("A", "two") && !t.env_is("SECRET", "two"));
    }

    #[test]
    fn the_names_of_one_list_are_not_the_names_of_the_next() {
        let t = Text::new(CONTAINER);
        assert_eq!(t.names_under("env"), ["A", "SECRET", "B"]);
        assert_eq!(t.names_under("volumeMounts"), ["work", "tmp"]);
        assert_eq!(t.mount_path("tmp"), "/tmp");
        assert_eq!(t.mount_path("A"), "");
    }

    #[test]
    fn after_keeps_the_lines_that_follow() {
        let t = Text::new("a\nb\nc\na\nd\n");
        assert_eq!(t.after("^a$", 1).as_str(), "a\nb\na\nd\n");
    }
}
