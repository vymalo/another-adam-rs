//! `helm template` of the coder's chart, with the values of one case.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::util::{Captured, Cmd, root};

/// The chart, from the repository root.
pub const CHART: &str = "deploy/coder";
/// The tag of every golden.
pub const TAG: &str = "image.tag=sha-abc1234";

/// One case: the values given on the command line, and the text of a values file.
#[derive(Clone)]
pub struct Values {
    chart: PathBuf,
    args: Vec<String>,
    file: Option<String>,
}

/// The chart with no namespace, and the tag of the goldens.
pub fn bare() -> Values {
    Values {
        chart: root().join(CHART),
        args: Vec::new(),
        file: None,
    }
    .set(TAG)
}

/// The chart in the namespace `coder-ns`, with the tag of its own values.
pub fn plain() -> Values {
    in_namespace("coder-ns")
}

/// The chart in a namespace, with the tag of its own values.
pub fn in_namespace(namespace: &str) -> Values {
    let mut v = bare();
    v.args = vec!["--namespace".into(), namespace.into()];
    v
}

/// The chart in the namespace `coder-ns`, with the tag of the goldens.
pub fn tagged() -> Values {
    plain().set(TAG)
}

/// `tagged`, with the run pods on.
pub fn run_pods() -> Values {
    tagged().set("runPods.enabled=true")
}

impl Values {
    fn flag(mut self, flag: &str, value: &str) -> Self {
        self.args.push(flag.into());
        self.args.push(value.into());
        self
    }

    /// `--set key=value`: Helm reads the type from the value.
    pub fn set(self, pair: &str) -> Self {
        self.flag("--set", pair)
    }

    /// Several `--set`.
    pub fn sets(self, pairs: &[&str]) -> Self {
        pairs.iter().fold(self, |v, pair| v.set(pair))
    }

    /// `--set-string key=value`.
    pub fn string(self, pair: &str) -> Self {
        self.flag("--set-string", pair)
    }

    /// `--set-json key=value`.
    pub fn json(self, pair: &str) -> Self {
        self.flag("--set-json", pair)
    }

    /// The text of a values file (`-f`).
    pub fn values(mut self, yaml: &str) -> Self {
        self.file = Some(yaml.into());
        self
    }

    /// The version of Kubernetes the chart is rendered for.
    pub fn kube(self, version: &str) -> Self {
        self.flag("--kube-version", version)
    }

    /// `config.role`, or the default role when it is empty.
    pub fn role(self, role: &str) -> Self {
        if role.is_empty() {
            self
        } else {
            self.set(&format!("config.role={role}"))
        }
    }

    /// Another folder that holds the chart.
    pub fn chart(mut self, chart: &Path) -> Self {
        self.chart = chart.into();
        self
    }

    /// Only the manifest of one template.
    pub fn only(self, template: &str) -> Self {
        self.flag("--show-only", template)
    }

    /// `--debug`: a manifest that is no YAML is printed too.
    pub fn debug(mut self) -> Self {
        self.args.push("--debug".into());
        self
    }

    /// What tells this case from the default one, for a message.
    pub fn describe(&self) -> String {
        let mut line = self.args.join(" ");
        if self.file.is_some() {
            line.push_str(" -f <a values file>");
        }
        line
    }

    /// The command. The values file goes to its standard input.
    fn command(&self) -> Cmd {
        let cmd = Cmd::new("helm")
            .args(["template", "coder"])
            .arg(&self.chart)
            .args(&self.args);
        match &self.file {
            Some(yaml) => cmd.args(["-f", "-"]).stdin_text(yaml),
            None => cmd,
        }
    }

    /// Runs `helm template`.
    pub fn template(&self) -> Result<Captured> {
        self.command().capture()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flags_keep_their_order_and_a_file_goes_to_the_input() {
        let v = tagged().set("a=1").string("b=2").role("").role("worker");
        assert_eq!(
            v.describe(),
            "--namespace coder-ns --set image.tag=sha-abc1234 --set a=1 --set-string b=2 --set config.role=worker"
        );
        let line = plain().values("a: 1\n").command().line();
        assert!(line.starts_with("+ helm template coder /"), "{line}");
        assert!(line.ends_with("--namespace coder-ns -f -"), "{line}");
        assert_eq!(bare().describe(), "--set image.tag=sha-abc1234");
    }
}
