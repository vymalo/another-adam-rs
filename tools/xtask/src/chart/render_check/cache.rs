//! The package cache (ADR 0040): the chart mounts none.

use super::*;

pub fn run(t: &mut Sheet) {
    // The package cache (ADR 0040, amended 2026-11-26): the chart mounts none. /cache is a directory of each container's
    // own file system, lost with the pod, and a deployment that wants a cache gives each run its own claim through the
    // platform. The chart only says which claims a run pod may mount: the work claim and cache.allowedClaims, and no other.
    let r = t.render(tagged());
    t.check(
        "cache: no cache volume, mount or claim",
        r.lacks("name: cache$|mountPath: /cache|coder-cache"),
    );
    t.check(
        "cache: the default render is still the golden",
        r.is_golden("combined"),
    );
    let r = t.render(tagged().set("cache.allowedClaims={shared-cache}"));
    t.check(
        "cache.allowedClaims: the coder pods still mount no /cache",
        r.lacks("mountPath: /cache"),
    );
    t.check(
        "cache.allowedClaims: the chart creates no claim",
        r.lacks("^kind: PersistentVolumeClaim$"),
    );
    t.check(
        "cache.allowedClaims: /work is still the per-pod claim",
        r.sts().has("name: work$"),
    );
    t.check(
        "cache: the image's own variables are left alone (no CARGO_HOME, no npm cache variable)",
        r.lacks("CARGO_HOME|npm_config_cache|NPM_CONFIG_CACHE"),
    );
    t.check(
        "cache: no registry credential is rendered",
        r.lacks("NPM_TOKEN|NODE_AUTH_TOKEN|CARGO_REGISTRY_TOKEN|CARGO_REGISTRIES_|_authToken"),
    );
    let r = t.render(
        tagged()
            .set("runPods.enabled=true")
            .set("cache.allowedClaims={shared-cache}"),
    );
    t.check(
        "cache with run pods on: the render equals tests/golden/cache.yaml",
        r.is_golden("cache"),
    );
    t.check(
        "cache with run pods: the pod template mounts no /cache",
        r.run_pod().lacks("mountPath: /cache$"),
    );
    t.check("cache with run pods: the admission policy lets a run pod mount the work claim and the admitted claim, no other", r.policy().contains("claimName in ['work-coder-0', 'shared-cache']"));
    t.check(
        "cache with run pods: ... and still no Secret volume",
        r.policy().lacks_text("has(v.secret)"),
    );
    let r = t.render(tagged().set("runPods.enabled=true"));
    t.check(
        "no allowed claim with run pods: the policy names the work claim alone",
        r.policy().contains("claimName == 'work-coder-0'"),
    );
    let r = t.render(
        tagged()
            .set("runPods.enabled=true")
            .set("cache.allowedClaims={team-a.cache,team-b-cache}"),
    );
    t.check(
        "several allowed claims: the work claim and each of them",
        r.policy()
            .contains("claimName in ['work-coder-0', 'team-a.cache', 'team-b-cache']"),
    );
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("front.replicas=2")
            .set("cache.allowedClaims={shared-cache}"),
    );
    t.check(
        "split: neither the worker nor the front mounts /cache",
        r.lacks("mountPath: /cache"),
    );
    let r = t.render(
        tagged()
            .set("config.role=control-plane")
            .set("cache.allowedClaims={shared-cache}"),
    );
    t.check(
        "control plane: no cache mount and no claim",
        r.lacks("mountPath: /cache|^kind: PersistentVolumeClaim$"),
    );

    t.refused(
        "refused: cache.allowedClaims that is not a list",
        tagged().set("cache.allowedClaims=shared-cache"),
    );
    t.refused(
        "refused: an allowed claim with an empty label",
        tagged().set("cache.allowedClaims={a..b}"),
    );
    t.refused("refused: an allowed claim with a label longer than 63 characters", tagged().set("cache.allowedClaims={aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa}"));
    t.refused(
        "refused: an allowed claim with an upper-case letter",
        tagged().set("cache.allowedClaims={Cache}"),
    );
    t.refused(
        "refused: an allowed claim that is not a name",
        tagged().set("cache.allowedClaims={Not_A_Claim}"),
    );
    t.refused(
        "refused: an empty allowed claim",
        tagged().json(r#"cache.allowedClaims=[""]"#),
    );
}
