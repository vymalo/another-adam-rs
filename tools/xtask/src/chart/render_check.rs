//! The properties the design depends on, asserted on the rendered chart, so a careless edit to the templates or the
//! values fails CI instead of exposing the coder. Needs helm 4 and no cluster.
//!
//! Each section is a file below `render_check/`, and renders what it asks about itself, so the sections run side by
//! side and one can be run alone (`cargo xtask chart render-check model`). A new check is a line of its section:
//! `t.check(name, passed)`, `t.refused(name, values)` or `t.renders(name, values)`.

mod render;
mod text;

mod a2a;
mod activity;
mod cache;
mod database;
mod database_pool;
mod egress_proxy;
mod exposure;
mod extra_mcp;
mod git_sandbox;
mod github_app;
mod github_mcp;
mod github_owners;
mod key_safety;
mod leaf;
mod memory;
mod model;
mod model_auth;
mod model_profiles;
mod model_url;
mod notes;
mod placement;
mod run_pod_images;
mod run_pod_policy;
mod run_pod_values;
mod run_pods;
mod settings_file;
mod split;
mod urgency;
mod verify;
mod worker_settings;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use serde_json::{Value, json};

use render::Pod::{Front, Worker};
pub use render::{Pod, Render};
use render::{Setting, key_table, schema_settings};
use text::Text;

use super::goldens;
use super::values::{CHART, Values, bare, plain, run_pods as with_run_pods, tagged};
use crate::util::{Cmd, TempDir, read, root};

// What more than one section asks about.

/// An existing database instead of the chart's own.
const EXT_DB: [&str; 2] = [
    "database.enabled=false",
    "database.existingSecret.name=coder-db-uri",
];
/// What the role that runs workers reads: the model and GitHub, then the workspace and the checks.
const MODEL_AND_GITHUB: &str = "name: (MODEL_API_KEY|GITHUB_TOKEN|MODEL_BASE_URL|MODEL)$";
const WORKSPACE_AND_CHECKS: &str = "name: (WORKSPACE_ROOT|WORKSPACE_SWEEP_SECS|WORKERS|MAX_CHECK_CYCLES|CHECK_TIMEOUT_SECS|ALLOWED_REPO_HOSTS|GITHUB_API_URL|PR_DRAFT|GIT_AUTHOR_NAME|GIT_AUTHOR_EMAIL)$";
/// What the front of the coder reads: the A2A tokens, the database and the public URL.
const FRONT_ENV: &str = "name: (A2A_BEARER_TOKENS|DATABASE_URL|PUBLIC_URL)$";
/// A storage class more than one node can write to.
const RWX_CLASS: &str = "longhorn-rwx";
/// The names of the admission policy and of the two network policies of the run pods.
const POLICY: &str = "coder-coder-ns-run-pods";
const RUN_PODS: &str = "coder-run-pods";
const EGRESS: &str = "coder-egress";

/// The three values a GitHub App needs. The checks that use it are about the App's wiring, not about where its
/// commands run, so it accepts what the chart refuses by default: a key file next to the commands of a run
/// (`key_safety` asserts the refusal).
fn app() -> Values {
    plain()
        .set("github.auth=app")
        .set("github.app.id=1234567")
        .set("github.app.installationId=98765432")
        .set("github.app.privateKeySecret=coder-github-app")
        .set("runPods.allowCommandsNextToSecrets=true")
}

/// The keys of a JSON object, sorted.
fn keys(object: &Value) -> Vec<&str> {
    object
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default()
}

/// One group of checks.
#[derive(Clone, Copy, ValueEnum, PartialEq, Eq, Debug)]
pub enum Section {
    Model,
    ModelAuth,
    Exposure,
    Split,
    Placement,
    GithubApp,
    GithubMcp,
    GithubOwners,
    ExtraMcp,
    ModelProfiles,
    ModelUrl,
    Database,
    RunPods,
    RunPodImages,
    GitSandbox,
    RunPodPolicy,
    EgressProxy,
    RunPodValues,
    A2a,
    Cache,
    KeySafety,
    Notes,
    WorkerSettings,
    Memory,
    Activity,
    DatabasePool,
    SettingsFile,
    Urgency,
    Leaf,
    Verify,
}

impl Section {
    fn run(self, t: &mut Sheet) {
        match self {
            Self::Model => model::run(t),
            Self::ModelAuth => model_auth::run(t),
            Self::Exposure => exposure::run(t),
            Self::Split => split::run(t),
            Self::Placement => placement::run(t),
            Self::GithubApp => github_app::run(t),
            Self::GithubMcp => github_mcp::run(t),
            Self::GithubOwners => github_owners::run(t),
            Self::ExtraMcp => extra_mcp::run(t),
            Self::ModelProfiles => model_profiles::run(t),
            Self::ModelUrl => model_url::run(t),
            Self::Database => database::run(t),
            Self::RunPods => run_pods::run(t),
            Self::RunPodImages => run_pod_images::run(t),
            Self::GitSandbox => git_sandbox::run(t),
            Self::RunPodPolicy => run_pod_policy::run(t),
            Self::EgressProxy => egress_proxy::run(t),
            Self::RunPodValues => run_pod_values::run(t),
            Self::A2a => a2a::run(t),
            Self::Cache => cache::run(t),
            Self::KeySafety => key_safety::run(t),
            Self::Notes => notes::run(t),
            Self::WorkerSettings => worker_settings::run(t),
            Self::Memory => memory::run(t),
            Self::Activity => activity::run(t),
            Self::DatabasePool => database_pool::run(t),
            Self::SettingsFile => settings_file::run(t),
            Self::Urgency => urgency::run(t),
            Self::Leaf => leaf::run(t),
            Self::Verify => verify::run(t),
        }
    }
}

/// What the checks read beside the renders.
pub struct Chart {
    /// The key table of `templates/_config.tpl`.
    table: Vec<Setting>,
    /// The settings of adam-coder's schema.
    schema: BTreeMap<String, (String, char)>,
}

impl Chart {
    pub fn load() -> Result<Self> {
        let schema = read("docs/reference/adam-coder.config.schema.json")?;
        Ok(Self {
            table: key_table(&read(&format!("{CHART}/templates/_config.tpl"))?),
            schema: schema_settings(&serde_json::from_str(&schema).context("read the schema")?),
        })
    }

    fn golden(&self, name: &str) -> Result<String> {
        read(&format!("{CHART}/tests/golden/{name}.yaml"))
    }
}

/// The checks of one section, in order.
struct Sheet<'a> {
    chart: &'a Chart,
    lines: Vec<(bool, String)>,
}

impl<'a> Sheet<'a> {
    fn new(chart: &'a Chart) -> Self {
        Self {
            chart,
            lines: Vec::new(),
        }
    }

    fn check(&mut self, name: &str, passed: bool) {
        self.lines.push((passed, name.to_string()));
    }

    /// Renders those values. A render that fails is a failed check of its own, and what is asked of it is asked of
    /// an empty render.
    fn render(&mut self, values: Values) -> Render<'a> {
        let why = match values.template() {
            Ok(out) if out.success() => return Render::new(self.chart, out.stdout),
            Ok(out) => out.stderr,
            Err(e) => format!("{e:#}"),
        };
        self.check(
            &format!("helm renders {}: {}", values.describe(), why.trim()),
            false,
        );
        Render::new(self.chart, String::new())
    }

    /// The chart takes those values.
    fn renders(&mut self, name: &str, values: Values) {
        let passed = values.template().is_ok_and(|out| out.success());
        self.check(name, passed);
    }

    /// The chart refuses those values. An argument helm itself cannot read is no refusal of the chart.
    fn refused(&mut self, name: &str, values: Values) {
        let passed = values
            .template()
            .is_ok_and(|out| !out.success() && !out.stderr.contains("failed parsing --set"));
        self.check(name, passed);
    }

    /// What helm says about those values, on both streams.
    fn error(&self, values: Values) -> Text {
        Text::new(
            values
                .template()
                .map_or_else(|e| format!("{e:#}"), |out| out.combined()),
        )
    }

    /// A committed golden, read as a render.
    fn golden(&mut self, name: &str) -> Render<'a> {
        let text = self.chart_file(&format!("tests/golden/{name}.yaml"));
        Render::new(self.chart, text)
    }

    /// Whether the chart's key table is the schema's: the same variables, keys and kinds.
    fn table_is_the_schema(&self) -> bool {
        let table: BTreeMap<_, _> = self
            .chart
            .table
            .iter()
            .map(|s| (s.key.clone(), (s.var.clone(), s.kind)))
            .collect();
        !table.is_empty() && table == self.chart.schema
    }

    /// The text of a file of the chart; a missing one is a failed check.
    fn chart_file(&mut self, rel: &str) -> String {
        read(&format!("{CHART}/{rel}")).unwrap_or_else(|e| {
            self.check(&format!("{e:#}"), false);
            String::new()
        })
    }

    /// The production example.
    fn production(&mut self) -> String {
        self.chart_file("examples/production.values.yaml")
    }

    /// `database.imageName` of the chart's values.
    fn database_image(&mut self) -> String {
        self.chart_file("values.yaml")
            .lines()
            .find_map(|l| l.strip_prefix("  imageName: "))
            .and_then(|v| v.split_whitespace().next())
            .unwrap_or("")
            .to_string()
    }
}

/// Runs the sections on every core, and returns their lines in the order they were given.
fn run_sections(chart: &Chart, sections: &[Section]) -> Vec<(bool, String)> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(sections.len());
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(section) = sections.get(i) else {
                return done;
            };
            let mut t = Sheet::new(chart);
            section.run(&mut t);
            done.push((i, t.lines));
        }
    };
    let mut done: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..workers).map(|_| s.spawn(work)).collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().expect("a section panicked"))
            .collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().flat_map(|(_, lines)| lines).collect()
}

pub fn run(section: Option<Section>) -> Result<()> {
    if !crate::util::which("helm") {
        bail!("render-check: helm is not on the PATH");
    }
    let chart = Chart::load()?;
    let sections = section.map_or_else(|| Section::value_variants().to_vec(), |s| vec![s]);
    let lines = run_sections(&chart, &sections);
    for (passed, name) in &lines {
        println!("{} {name}", if *passed { "ok  " } else { "FAIL" });
    }
    let failed = lines.iter().filter(|(passed, _)| !passed).count();
    if failed > 0 {
        bail!("render checks FAILED: {failed} of {}", lines.len());
    }
    println!("render checks passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chart_s_key_table_and_the_schema_are_read() {
        let chart = Chart::load().unwrap();
        assert!(chart.table.len() > 100, "{} settings", chart.table.len());
        assert!(Sheet::new(&chart).table_is_the_schema());
    }

    #[test]
    fn a_golden_answers_what_the_checks_ask() {
        let chart = Chart::load().unwrap();
        let mut t = Sheet::new(&chart);
        let r = t.golden("a2a-split");
        assert!(r.sts().env_is("ROLE", "worker"));
        assert!(r.doc("Deployment").env_is("ROLE", "control-plane"));
        assert!(r.keys_in_schema(Worker) && r.keys_in_schema(Front));
        assert!(r.keeps_identity());
        assert!(!r.is_golden("combined") && r.is_golden("a2a-split"));
        let r = t.golden("run-pods");
        assert_eq!(r.sidecar_names(), ["git-sandbox", "github-mcp"]);
        assert!(r.run_pod().has("^kind: Pod$") && r.allow_list().line("github.com"));
        assert_eq!(r.sandbox().mount_path("work"), "/work");
        assert!(r.database_url_is(1, "coder-db-app", "uri"));
        assert!(!r.database_url_is(1, "coder-db-app", "other"));
        assert!(t.lines.is_empty(), "every golden was there");
    }

    #[test]
    fn an_edited_golden_is_no_golden_any_more() {
        let chart = Chart::load().unwrap();
        let text = chart.golden("combined").unwrap();
        assert!(Render::new(&chart, text.clone()).is_golden("combined"));
        let r = Render::new(
            &chart,
            text.replace("type: ClusterIP", "type: LoadBalancer"),
        );
        assert!(!r.is_golden("combined") && r.has("type: (LoadBalancer|NodePort)"));
    }
}
