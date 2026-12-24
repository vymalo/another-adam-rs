//! No shared writable cache (ADR 0040, amended 2026-11-26; ADR 0041, decision 2): two people's runs cannot share a
//! poisoned file. The chart mounts no cache, so /cache is a directory of each run container's own file system; a run pod
//! may mount a cache claim only when the deployment names it in `cache.allowedClaims`, and the admission policy refuses
//! any other claim. What it proves, on a real cluster:
//!
//! * the rendered template of a run pod carries no cache volume and no mount at /cache;
//! * run A writes a file under /cache and run B, another admitted run pod, does not see it, and its pnpm store
//!   (/cache/pnpm-store) is its own;
//! * the control: two pods that both mount the same claim at /cache DO share the file, so the check above can fail;
//! * the admission policy admits a run pod that mounts the work claim and a claim named in `cache.allowedClaims`, and
//!   refuses one that mounts a claim it does not name.

use anyhow::{Context, Result, bail};

use super::kube::{Kube, WORK_CLAIM, image, ok, plain_pod, require_image, say, tail, with_claim};
use super::template;
use crate::util::{TempDir, env_or};

pub fn run() -> Result<()> {
    let kube = Kube::from_env();
    check(&kube).inspect_err(|_| kube.show_pods())
}

/// One line of shell in the run container of a pod must succeed.
fn must(kube: &Kube, pod: &str, script: &str, or: &str) -> Result<()> {
    let out = kube.exec(pod, "run", &["sh", "-c", script])?;
    if !out.success() {
        bail!("{or}: {}", tail(&out.combined(), 300));
    }
    Ok(())
}

/// A run pod that mounts one more claim, at /cache.
fn with_cache(pod: &str, claim: &str) -> Result<String> {
    let mount = "        - name: tools\n          mountPath: /opt/adam/bin\n";
    let mounted = template::insert_after(
        pod,
        mount,
        "        - name: cache\n          mountPath: /cache\n",
    )?;
    template::insert_after(
        &mounted,
        "    - name: tools\n      emptyDir: {}\n",
        &format!("    - name: cache\n      persistentVolumeClaim:\n        claimName: {claim}\n"),
    )
}

fn check(kube: &Kube) -> Result<()> {
    let work = TempDir::new("cache-isolation")?;
    let (repository, tag) = (env_or("IMAGE", "adam-run-test"), env_or("TAG", "ci"));
    let image = image();
    require_image(&image)?;
    kube.check_version()?;

    say("the namespace, the work claim, and two claims a deployment might admit as a cache");
    kube.make_claims(&[WORK_CLAIM, "user-cache", "other-cache"])?;

    say("the chart's run-pod objects, with cache.allowedClaims={user-cache}");
    let render = template::values(&kube.namespace, &repository, &tag)
        .set(&format!(
            "runPods.repositoryImages.allowedPrefixes={{{repository}:}}"
        ))
        .set("cache.allowedClaims={user-cache}")
        .set("runPods.quota.pods=4")
        .template()?;
    if !render.success() {
        bail!("the chart did not render: {}", tail(&render.stderr, 700));
    }
    let objects = template::objects(&render.stdout, |kind, name| {
        template::is_run_pod_kind(kind) || kind == "NetworkPolicy" && name.ends_with("-run-pods")
    });
    kube.apply(&objects)?;
    kube.check_admission_policies()?;

    say("the rendered template and policy carry no shared cache");
    let pod_template = kube.pod_template()?;
    let ends = |end: &str| pod_template.lines().any(|line| line.ends_with(end));
    if ends("mountPath: /cache") || ends("name: cache") {
        bail!(
            "the run pod template has a cache volume or a mount at /cache: the chart still provides a shared cache"
        );
    }
    ok("the run pod template mounts no /cache and has no cache volume");
    if !objects.contains(&format!("claimName in ['{WORK_CLAIM}', 'user-cache']")) {
        bail!("the admission policy does not admit the work claim and cache.allowedClaims");
    }
    ok("the admission policy admits the work claim and the one claim cache.allowedClaims names");

    let coder = kube.as_coder(work.path())?;
    check_two_runs(kube, &coder, &pod_template)?;
    check_control(kube, &image)?;

    say("the admission policy: cache.allowedClaims is the whole list");
    let pod = template::run_pod(&pod_template, "cache-check")?;
    coder
        .dry_run(&with_cache(&pod, "user-cache")?)
        .context("the admission policy refused a claim cache.allowedClaims names (user-cache)")?;
    ok("admitted: a run pod that mounts a claim cache.allowedClaims names");
    match coder.dry_run(&with_cache(&pod, "other-cache")?) {
        Ok(()) => bail!(
            "the admission policy admitted a claim cache.allowedClaims does not name (other-cache)"
        ),
        Err(e) if format!("{e:#}").contains("ValidatingAdmissionPolicy") => {}
        Err(e) => return Err(e.context("refused, but not by the admission policy")),
    }
    ok("refused: a run pod that mounts a claim cache.allowedClaims does not name");

    say("the cache isolation check passed");
    Ok(())
}

fn check_two_runs(kube: &Kube, coder: &Kube, pod_template: &str) -> Result<()> {
    say("two run pods made from the chart's template, as the coder's ServiceAccount");
    let pods = ["cache-a", "cache-b"];
    kube.delete_pods(&pods)?;
    for name in pods {
        coder
            .create(&template::run_pod(pod_template, name)?)
            .with_context(|| {
                format!("the admission policy refused {name}, made from the chart's template")
            })?;
    }
    for name in pods {
        kube.wait_ready(name, 180)?;
    }

    say("run A writes a file into the cache path, as a poisoned build would");
    must(
        kube,
        "cache-a",
        r#"mkdir -p /cache/pnpm-store /cache/cargo && printf poison > /cache/pnpm-store/poison && printf "[build]\nrustc-wrapper = /work/evil\n" > /cache/cargo/config.toml"#,
        "run A could not write under /cache",
    )?;
    must(
        kube,
        "cache-a",
        "test -f /cache/cargo/config.toml && test -f /cache/pnpm-store/poison",
        "run A's own /cache does not hold what it wrote",
    )?;
    ok("run A's own /cache holds the file it wrote");

    say("run B's build never reads it");
    must(
        kube,
        "cache-b",
        "if [ -e /cache/cargo/config.toml ] || [ -e /cache/pnpm-store/poison ]; then echo POISON-VISIBLE; exit 1; fi",
        "run B sees the file run A wrote under /cache: the runs share a cache",
    )?;
    ok("run B does not see run A's file under /cache");
    must(
        kube,
        "cache-b",
        "mkdir -p /cache/pnpm-store && test -w /cache/pnpm-store && test ! -e /cache/pnpm-store/poison",
        "run B's pnpm store at /cache/pnpm-store is not its own and writable",
    )?;
    ok("run B's pnpm store (/cache/pnpm-store) is its own and writable");
    kube.delete_pods(&pods)
}

/// The shape the chart used to render: a cache claim mounted at /cache by every run. The admin makes it, because the
/// admission policy refuses this shape to the coder's ServiceAccount.
fn check_control(kube: &Kube, image: &str) -> Result<()> {
    say(
        "the control: two pods that both mount one claim at /cache do share the file (so the check above can fail)",
    );
    let pods = ["shared-a", "shared-b"];
    kube.delete_pods(&pods)?;
    for name in pods {
        let pod = plain_pod(name, "run", image, &["tini", "--", "sleep", "600"]);
        kube.apply_object(&with_claim(pod, "user-cache", "/cache"))?;
    }
    for name in pods {
        kube.wait_ready(name, 180)?;
    }
    must(
        kube,
        "shared-a",
        "mkdir -p /cache && printf shared > /cache/control.txt",
        "the control's first pod could not write to the shared claim",
    )?;
    must(
        kube,
        "shared-b",
        "test -f /cache/control.txt",
        "the control did not share the file: this check proves nothing",
    )?;
    ok("the control: a shared cache claim does carry one pod's file to the other");
    kube.delete_pods(&pods)
}
