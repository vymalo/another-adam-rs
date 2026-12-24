//! One render of the chart, and the parts the checks ask about.
//!
//! A setting that is not a secret and not per pod is a key of the `adam.yaml` the chart renders into a ConfigMap
//! (ADR 0099), not a variable of the pod. Most checks ask about the variables (`MODEL_AUTH` is `key`), so `sts`, `doc`
//! and `has` read a view of the render in which each setting of that file is written back as the variable it stands
//! for. What is asserted is then true of the file the pod reads. The checks about the shape itself (the ConfigMap,
//! the mount, what is left in `env`) read the render as it is: `raw`, `raw_doc`.

use std::collections::BTreeMap;

use serde_json::Value;

use super::text::{Text, at_key};
use super::{Chart, POLICY};

/// The pod whose settings are asked: the worker (or the one combined pod), or the front of `topology=split`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pod {
    Worker,
    Front,
}

/// One line of the chart's key table: a variable, its key in `adam.yaml` and its kind.
pub struct Setting {
    pub var: String,
    pub key: String,
    pub kind: char,
}

/// The key table of `templates/_config.tpl`: the lines of three words.
pub fn key_table(tpl: &str) -> Vec<Setting> {
    tpl.lines()
        .filter_map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            let [var, key, kind] = words[..] else {
                return None;
            };
            let is_var = var.len() > 1
                && var.starts_with(|c: char| c.is_ascii_uppercase())
                && var
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            let is_key = key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.".contains(c));
            (is_var && is_key && kind.len() == 1 && "sibjln".contains(kind)).then(|| Setting {
                var: var.into(),
                key: key.into(),
                kind: kind.chars().next().unwrap_or('s'),
            })
        })
        .collect()
}

/// The YAML documents of a render.
fn split_docs(text: &str) -> Vec<String> {
    let mut docs = vec![String::new()];
    for l in text.lines() {
        if l == "---" {
            docs.push(String::new());
        } else if let Some(doc) = docs.last_mut() {
            doc.push_str(l);
            doc.push('\n');
        }
    }
    docs
}

fn is_kind(doc: &str, kind: &str) -> bool {
    doc.lines()
        .any(|l| l.strip_prefix("kind: ").is_some_and(|k| k == kind))
}

/// `metadata.name`: the first name at that depth.
fn name_of(doc: &str) -> &str {
    doc.lines()
        .find_map(|l| l.strip_prefix("  name: "))
        .unwrap_or("")
}

/// The text of a block scalar of a ConfigMap (`  key: |`), without its indentation.
fn block(doc: &str, key: &str) -> String {
    let head = format!("  {key}: |");
    let mut out = String::new();
    for l in doc.lines().skip_while(|l| *l != head).skip(1) {
        match l.strip_prefix("    ") {
            Some(line) => out.push_str(line),
            None if l.trim().is_empty() => {}
            None => break,
        }
        out.push('\n');
    }
    out
}

fn unquote(value: &str) -> &str {
    let v = value.trim_start_matches(' ');
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            return &v[1..v.len() - 1];
        }
    }
    v
}

/// The keys of an `adam.yaml` as `(a.b.c, value)`, a list as its items joined by commas (the lists come last).
fn flatten(yaml: &str) -> Vec<(String, String)> {
    let mut path: Vec<String> = Vec::new();
    let mut scalars = Vec::new();
    let mut lists: Vec<(String, String)> = Vec::new();
    for l in yaml.lines() {
        let line = l.trim_start_matches(' ');
        if line.is_empty() || l.starts_with('#') {
            continue;
        }
        let depth = (l.len() - line.len()) / 2;
        if let Some(item) = line.strip_prefix("- ") {
            let key = path[..path.len().min(depth + 1)].join(".");
            match lists.iter_mut().find(|(k, _)| *k == key) {
                Some((_, items)) => {
                    items.push(',');
                    items.push_str(unquote(item));
                }
                None => lists.push((key, unquote(item).into())),
            }
            continue;
        }
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        path.resize(depth, String::new());
        path.push(key.into());
        let value = value.trim_start_matches(' ');
        if !value.is_empty() {
            scalars.push((path.join("."), unquote(value).into()));
        }
    }
    scalars.extend(lists);
    scalars
}

/// The settings of an `adam.yaml` as the variables they stand for. A secret is named in the file as `${VAR}` and is
/// still a variable of the pod, so it is left out. A JSON value is one variable, whatever it holds.
fn as_variables(settings: &[(String, String)], table: &[Setting]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = String::new();
    for (key, value) in settings {
        let whole = table.iter().rfind(|s| s.key == *key);
        let inside = || {
            table.iter().rfind(|s| {
                s.kind == 'j'
                    && key
                        .strip_prefix(s.key.as_str())
                        .is_some_and(|k| k.starts_with('.'))
            })
        };
        let (setting, value) = match (whole, whole.is_none().then(inside).flatten()) {
            (Some(s), _) => (s, value.as_str()),
            (None, Some(s)) => (s, "{json}"),
            (None, None) => continue,
        };
        if seen.contains(&setting.key.as_str()) || value == format!("${{{}}}", setting.var) {
            continue;
        }
        seen.push(&setting.key);
        out.push_str(&format!(
            "            - name: {}\n              value: \"{value}\"\n",
            setting.var
        ));
    }
    out
}

pub struct Render<'a> {
    chart: &'a Chart,
    raw: Text,
    docs: Vec<String>,
    viewed: Text,
    worker: Vec<(String, String)>,
    front: Vec<(String, String)>,
}

impl<'a> Render<'a> {
    pub fn new(chart: &'a Chart, text: String) -> Self {
        let docs = split_docs(&text);
        let mut r = Self {
            chart,
            raw: Text::new(text),
            docs,
            viewed: Text::new(""),
            worker: Vec::new(),
            front: Vec::new(),
        };
        r.worker = flatten(&r.adam_yaml(Pod::Worker));
        r.front = flatten(&r.adam_yaml(Pod::Front));
        r.viewed = Text::new(format!(
            "{}{}{}",
            r.raw.as_str(),
            as_variables(&r.worker, &chart.table),
            as_variables(&r.front, &chart.table)
        ));
        r
    }

    /// Whether a line of the render, or of its settings, matches.
    pub fn has(&self, pattern: &str) -> bool {
        self.viewed.has(pattern)
    }

    pub fn lacks(&self, pattern: &str) -> bool {
        self.viewed.lacks(pattern)
    }

    pub fn count(&self, pattern: &str) -> usize {
        self.viewed.count(pattern)
    }

    /// The render as it is.
    pub fn raw(&self) -> &Text {
        &self.raw
    }

    /// Whether the render is a golden (`tests/golden/<name>.yaml`), byte for byte.
    pub fn is_golden(&self, name: &str) -> bool {
        self.chart
            .golden(name)
            .is_ok_and(|g| g == self.raw.as_str())
    }

    /// The documents of a kind, as rendered.
    pub fn raw_doc(&self, kind: &str) -> Text {
        self.pick(|d| is_kind(d, kind))
    }

    /// The document of a kind and a name, as rendered.
    pub fn named(&self, kind: &str, name: &str) -> Text {
        self.pick(|d| {
            is_kind(d, kind) && d.lines().any(|l| l.strip_prefix("  name: ") == Some(name))
        })
    }

    fn pick(&self, wanted: impl Fn(&str) -> bool) -> Text {
        Text::new(
            self.docs
                .iter()
                .filter(|d| wanted(d))
                .map(String::as_str)
                .collect::<String>(),
        )
    }

    /// The documents of a kind, with the settings of the coder written back into the `env` of its container.
    pub fn doc(&self, kind: &str) -> Text {
        let mut out = String::new();
        for doc in self.docs.iter().filter(|d| is_kind(d, kind)) {
            let settings = match kind {
                "StatefulSet" => &self.worker,
                "Deployment" if name_of(doc).ends_with("-front") => &self.front,
                _ => {
                    out.push_str(doc);
                    continue;
                }
            };
            let mut containers = false;
            for l in doc.lines() {
                out.push_str(l);
                out.push('\n');
                containers |= l == "      containers:";
                if containers && l == "          env:" {
                    out.push_str(&as_variables(settings, &self.chart.table));
                    containers = false;
                }
            }
        }
        Text::new(out)
    }

    /// The StatefulSet, with the settings of the coder in its `env`.
    pub fn sts(&self) -> Text {
        self.doc("StatefulSet")
    }

    /// The init containers of the StatefulSet: its sidecars.
    pub fn sidecars(&self) -> Text {
        self.between("      initContainers:", |l| l == "      containers:")
    }

    /// The coder's own container.
    pub fn coder(&self) -> Text {
        let ends = ["volumes", "nodeSelector", "affinity", "tolerations"];
        self.between("      containers:", |l| {
            l.strip_suffix(':')
                .and_then(|l| l.strip_prefix("      "))
                .is_some_and(|key| ends.contains(&key))
        })
    }

    fn between(&self, head: &str, end: impl Fn(&str) -> bool) -> Text {
        let doc = self.sts();
        Text::new(
            doc.as_str()
                .lines()
                .skip_while(|l| *l != head)
                .skip(1)
                .take_while(|l| !end(l))
                .fold(String::new(), |out, l| out + l + "\n"),
        )
    }

    /// One sidecar of the StatefulSet.
    pub fn sidecar(&self, name: &str) -> Text {
        item(self.sidecars().as_str(), name)
    }

    /// The git sandbox (ADR 0041).
    pub fn sandbox(&self) -> Text {
        self.sidecar("git-sandbox")
    }

    /// The names of the pod's sidecars, in order.
    pub fn sidecar_names(&self) -> Vec<String> {
        item_names(self.sidecars().as_str())
    }

    fn volumes(&self) -> String {
        let doc = self.sts();
        doc.as_str()
            .lines()
            .skip_while(|l| *l != "      volumes:")
            .skip(1)
            .take_while(|l| !at_key(l, 6))
            .fold(String::new(), |out, l| out + l + "\n")
    }

    /// One volume of the pod (not a container of the same name).
    pub fn volume(&self, name: &str) -> Text {
        item(&self.volumes(), name)
    }

    /// The names of the pod's volumes.
    pub fn volume_names(&self) -> Vec<String> {
        item_names(&self.volumes())
    }

    /// `MODEL_BASE_URL` of the worker, with the lines that say where its value is.
    pub fn model_url(&self) -> Text {
        self.sts().after("name: MODEL_BASE_URL$", 4)
    }

    /// The template of a run pod (ADR 0019).
    pub fn run_pod(&self) -> Text {
        self.file("coder-run-pod", "pod.yaml")
    }

    /// The egress proxy's allow-list (ADR 0042).
    pub fn allow_list(&self) -> Text {
        self.file("coder-egress-allow", "allow.txt")
    }

    /// A file a ConfigMap holds.
    fn file(&self, config_map: &str, key: &str) -> Text {
        Text::new(block(self.named("ConfigMap", config_map).as_str(), key))
    }

    /// The admission policy of the run pods.
    pub fn policy(&self) -> Text {
        self.named("ValidatingAdmissionPolicy", POLICY)
    }

    /// The file of the extra MCP servers; `null` when it is missing or is no JSON.
    pub fn mcp(&self) -> Value {
        self.json("coder-mcp", "mcp.json")
    }

    /// The file of the model profiles; `null` when it is missing or is no JSON.
    pub fn profiles(&self) -> Value {
        self.json("coder-model-profiles", "model-profiles.json")
    }

    fn json(&self, config_map: &str, key: &str) -> Value {
        serde_json::from_str(self.file(config_map, key).as_str()).unwrap_or(Value::Null)
    }

    /// The Secret and the key of each `DATABASE_URL` of the render.
    fn database_urls(&self) -> Vec<(String, String)> {
        let mut urls = Vec::new();
        let mut on = false;
        let mut secret = "";
        for l in self.raw.as_str().lines() {
            if l.ends_with("name: DATABASE_URL") {
                on = true;
            } else if on && let Some(name) = l.trim_start().strip_prefix("name: ") {
                secret = name;
            } else if on && let Some(key) = l.trim_start().strip_prefix("key: ") {
                urls.push((secret.into(), key.into()));
                on = false;
            }
        }
        urls
    }

    /// Whether so many pods read `DATABASE_URL`, all of them from this Secret and key.
    pub fn database_url_is(&self, pods: usize, secret: &str, key: &str) -> bool {
        let urls = self.database_urls();
        urls.len() == pods && urls.iter().all(|(s, k)| s == secret && k == key)
    }

    /// The parts of a StatefulSet that must not change between topologies: its name, the immutable selector and the
    /// volume claim, so the volume is reused.
    fn identity(&self) -> Vec<String> {
        let doc = self.raw_doc("StatefulSet");
        let mut parts = Vec::new();
        let mut named = false;
        let mut on = false;
        for l in doc.as_str().lines() {
            if l.starts_with("  selector:") || l.starts_with("  volumeClaimTemplates:") {
                on = true;
            } else if l.starts_with("  template:") {
                on = false;
            }
            let name = !named && l.starts_with("  name: ");
            named |= name;
            if on || name || l.starts_with("  serviceName:") {
                parts.push(l.to_string());
            }
        }
        parts
    }

    /// Whether the StatefulSet keeps the identity of the default render: its volume is reused.
    pub fn keeps_identity(&self) -> bool {
        let Ok(golden) = self.chart.golden("combined") else {
            return false;
        };
        let identity = self.identity();
        !identity.is_empty() && identity == Render::new(self.chart, golden).identity()
    }

    /// The `adam.yaml` of a pod.
    pub fn adam_yaml(&self, pod: Pod) -> String {
        self.docs
            .iter()
            .filter(|d| is_kind(d, "ConfigMap"))
            .filter(|d| {
                let name = name_of(d);
                let front = name.ends_with("-front-config");
                match pod {
                    Pod::Front => front,
                    Pod::Worker => !front && name.ends_with("-config"),
                }
            })
            .map(|d| block(d, "adam.yaml"))
            .collect()
    }

    fn flat(&self, pod: Pod) -> &[(String, String)] {
        match pod {
            Pod::Worker => &self.worker,
            Pod::Front => &self.front,
        }
    }

    /// The settings of a pod's `adam.yaml`, one `a.b.c=value` a line.
    pub fn settings(&self, pod: Pod) -> Text {
        Text::new(
            self.flat(pod)
                .iter()
                .map(|(k, v)| format!("{k}={v}\n"))
                .collect::<String>(),
        )
    }

    /// Whether the pod's `adam.yaml` gives the variable this value.
    pub fn setting_is(&self, pod: Pod, var: &str, value: &str) -> bool {
        let Some(setting) = self.chart.table.iter().rfind(|s| s.var == var) else {
            return false;
        };
        self.flat(pod)
            .iter()
            .find(|(k, _)| *k == setting.key)
            .is_some_and(|(_, v)| v == value)
    }

    /// Whether the pod's `adam.yaml` has keys, and each is a key of the schema (a JSON value is one key).
    pub fn keys_in_schema(&self, pod: Pod) -> bool {
        let settings = self.flat(pod);
        !settings.is_empty()
            && settings.iter().all(|(k, _)| {
                let key = if k.starts_with("model.extra_body.") {
                    "model.extra_body"
                } else {
                    k
                };
                self.chart.schema.contains_key(key)
            })
    }

    /// The variables of the coder's container in that kind that carry a literal value, sorted. `ADAM_PROFILE` is
    /// left out: it picks the profile of the one binary (ADR 0109) and has no key.
    pub fn plain_env(&self, kind: &str) -> Vec<String> {
        let doc = self.raw_doc(kind);
        let mut name = "";
        let mut found = Vec::new();
        for l in doc
            .as_str()
            .lines()
            .skip_while(|l| *l != "      containers:")
        {
            if let Some(n) = l.strip_prefix("            - name: ") {
                name = n;
            } else if l.starts_with("              value: ") && !name.is_empty() {
                found.push(name.to_string());
                name = "";
            } else if l == "              valueFrom:" {
                name = "";
            }
        }
        found.retain(|n| n != "ADAM_PROFILE");
        found.sort();
        found
    }

    /// Whether no variable of that kind carries a literal value but those.
    pub fn only_plain_env(&self, kind: &str, allowed: &[&str]) -> bool {
        self.plain_env(kind)
            .iter()
            .all(|n| allowed.contains(&n.as_str()))
    }

    /// Whether the pod of that kind mounts `adam.yaml`, read-only, where the binaries read it without being told.
    pub fn mounts_adam_yaml(&self, kind: &str) -> bool {
        self.raw_doc(kind).contains(
            "            - name: config\n              mountPath: /etc/adam/adam.yaml\n              subPath: adam.yaml\n              readOnly: true\n",
        )
    }

    /// The `checksum/config` annotations of that kind.
    pub fn config_checksums(&self, kind: &str) -> Vec<String> {
        self.raw_doc(kind)
            .grep("checksum/config")
            .iter()
            .map(|l| l.to_string())
            .collect()
    }
}

/// The names of a list at the depth of a pod's containers and volumes.
fn item_names(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|l| l.strip_prefix("        - name: "))
        .map(str::to_string)
        .collect()
}

/// The item of that name of a list at the depth of a pod's containers and volumes.
fn item(list: &str, name: &str) -> Text {
    let head = format!("        - name: {name}");
    let mut on = false;
    let mut out = String::new();
    for l in list.lines() {
        if l.starts_with("        - name: ") {
            on = l == head;
        }
        if on {
            out.push_str(l);
            out.push('\n');
        }
    }
    Text::new(out)
}

/// The settings of a JSON schema, by key: the variable and the kind, in the letters of the chart's table.
pub fn schema_settings(schema: &Value) -> BTreeMap<String, (String, char)> {
    fn kind(v: &Value) -> char {
        let choice = v
            .get("oneOf")
            .or_else(|| v.get("anyOf"))
            .map(|c| c[0]["type"].as_str().unwrap_or(""));
        match (v.get("type").and_then(Value::as_str), choice) {
            (Some("array"), _) => 'l',
            (Some("string"), _) => 's',
            (None, None) => 'j',
            (_, Some("integer")) => 'i',
            (_, Some("number")) => 'n',
            (_, Some("boolean")) => 'b',
            _ => '?',
        }
    }
    fn walk(v: &Value, path: &mut Vec<String>, out: &mut BTreeMap<String, (String, char)>) {
        let Some(object) = v.as_object() else { return };
        if let Some(var) = object.get("x-adam-env").and_then(Value::as_str) {
            out.insert(path.join("."), (var.into(), kind(v)));
        }
        for (key, child) in object {
            let step = key != "properties";
            if step {
                path.push(key.clone());
            }
            walk(child, path, out);
            if step {
                path.pop();
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(schema, &mut Vec::new(), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adam_yaml_is_flattened_with_its_lists_last() {
        let yaml = "# schema\nworkers: 4\ngithub:\n  hosts:\n  - a.com\n  - \"b.com\"\n  draft: false\nmodel:\n  extra_body:\n    x: 'y'\n";
        let flat: Vec<String> = flatten(yaml)
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        assert_eq!(
            flat,
            [
                "workers=4",
                "github.draft=false",
                "model.extra_body.x=y",
                "github.hosts=a.com,b.com"
            ]
        );
    }

    #[test]
    fn a_setting_is_written_back_as_its_variable_and_a_secret_is_not() {
        let table = key_table(
            "WORKERS workers i\nKEY model.api_key s\nBODY model.extra_body j\nnot a setting line\n",
        );
        assert_eq!(table.len(), 3);
        let flat = |k: &str, v: &str| (k.to_string(), v.to_string());
        let vars = as_variables(
            &[
                flat("workers", "4"),
                flat("model.api_key", "${KEY}"),
                flat("model.extra_body.a", "1"),
                flat("model.extra_body.b", "2"),
                flat("unknown", "1"),
            ],
            &table,
        );
        let t = Text::new(vars);
        assert!(t.env_is("WORKERS", "4") && t.env_is("BODY", "{json}"));
        assert_eq!(t.count("name: BODY$"), 1, "a JSON value is one variable");
        assert!(t.lacks("KEY|unknown"));
    }

    #[test]
    fn a_block_ends_with_its_indentation() {
        let doc = "data:\n  a.txt: |\n    one\n\n    two\n  b.txt: |\n    three\n";
        assert_eq!(block(doc, "a.txt"), "one\n\ntwo\n");
        assert_eq!(block(doc, "none"), "");
    }

    #[test]
    fn the_schema_gives_the_kinds_of_the_chart_s_table() {
        let schema = serde_json::json!({"properties": {
            "workers": {"x-adam-env": "WORKERS", "oneOf": [{"type": "integer"}, {"type": "string"}]},
            "model": {"properties": {
                "alias": {"x-adam-env": "MODEL", "type": "string"},
                "extra_body": {"x-adam-env": "BODY"},
            }},
        }});
        let got = schema_settings(&schema);
        assert_eq!(got["workers"], ("WORKERS".into(), 'i'));
        assert_eq!(got["model.alias"], ("MODEL".into(), 's'));
        assert_eq!(got["model.extra_body"], ("BODY".into(), 'j'));
    }
}
