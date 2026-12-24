//! A repository's own image and the workspace image of a run pod (ADR 0052).

use super::*;

/// A placeholder: 64 times `a`.
const WS_DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const WS_IMAGE: &str = "registry.example/team/workspace@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub fn run(t: &mut Sheet) {
    // A repository's own image (ADR 0052, `use_repository_environment`): off by default, and then nothing of it renders;
    // with a prefix, the coder is told it and the admission policy admits a prefixed image for the `run` container alone
    // (the init containers keep the exact list). The chart's render is a contract the platform reads: with the value
    // empty it is byte-identical, and this section is what says so.
    let r = t.render(tagged());
    t.check(
        "repository images: off by default, nothing of it renders",
        r.lacks("RUN_POD_REPOSITORY_IMAGES|startsWith|repositoryImages"),
    );
    let r = t.render(with_run_pods());
    t.check(
        "repository images: run pods on and no prefix, nothing of it renders",
        r.lacks("RUN_POD_REPOSITORY_IMAGES|startsWith"),
    );
    t.check(
        "repository images: ... and the run-pods render is unchanged",
        r.is_golden("run-pods"),
    );
    let r = t.render(
        tagged()
            .set("runPods.enabled=false")
            .set("runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}"),
    );
    t.check(
        "repository images: run pods off renders nothing of it, even with a prefix",
        r.lacks("RUN_POD_REPOSITORY_IMAGES|startsWith"),
    );

    let r = t.render(with_run_pods().set(
        "runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/,registry.example:5000/team/}",
    ));
    t.check(
        "repository images: RUN_POD_REPOSITORY_IMAGES is the prefixes, comma-joined",
        r.sts().env_value("RUN_POD_REPOSITORY_IMAGES")
            == "ghcr.io/acme/,registry.example:5000/team/",
    );
    t.check(
        "repository images: ... rendered once",
        r.count("name: RUN_POD_REPOSITORY_IMAGES") == 1,
    );
    t.check(
        "repository images: the policy admits a prefix for the run container alone",
        r.policy().contains("c.name == 'run'"),
    );
    t.check(
        "repository images: ... the first prefix is a startsWith",
        r.policy().contains("c.image.startsWith('ghcr.io/acme/')"),
    );
    t.check(
        "repository images: ... and the second",
        r.policy()
            .contains("c.image.startsWith('registry.example:5000/team/')"),
    );
    t.check(
        "repository images: the exact list is still there, so the init containers keep it",
        r.policy()
            .contains("ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-6fde59f"),
    );
    t.check(
        "repository images: the tools image is in the exact list too",
        r.policy()
            .contains("ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234"),
    );
    t.check(
        "repository images: the prefix branch names the run container, never an init container",
        r.policy()
            .contains("(c.name == 'run' && (c.image.startsWith"),
    );
    let r = t.render(
        with_run_pods()
            .set("config.role=control-plane")
            .set("runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}"),
    );
    t.check(
        "repository images: a control plane gets none of it",
        r.lacks("RUN_POD_REPOSITORY_IMAGES|startsWith"),
    );
    let r = t.render(
        with_run_pods()
            .set("topology=split")
            .set("runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}"),
    );
    t.check(
        "repository images: split, the worker has it",
        r.sts().has("name: RUN_POD_REPOSITORY_IMAGES"),
    );
    t.check(
        "repository images: split, the front has none",
        r.doc("Deployment")
            .lacks("RUN_POD_REPOSITORY_IMAGES|startsWith"),
    );
    for bad in [
        "ghcr.io",
        "ghcr.io/acme",
        "*",
        "ghcr.io/acme/*",
        "${OWNER}/",
    ] {
        t.refused(
            &format!("repository images: {bad} is refused (it would admit a look-alike)"),
            with_run_pods().values(&format!(
                "runPods:\n  repositoryImages:\n    allowedPrefixes: [\"{bad}\"]\n"
            )),
        );
    }
    t.refused(
        "repository images: config.extraEnv may not set RUN_POD_REPOSITORY_IMAGES with a prefix",
        with_run_pods()
            .set("runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}")
            .string("config.extraEnv.RUN_POD_REPOSITORY_IMAGES=x"),
    );

    // The workspace image (ADR 0052, slices 7b and 7c): `runPods.workspaceImage`, empty by default. Empty, nothing of it
    // renders and the admission policy is byte-for-byte what it was (the golden says so). Set, it is one reference by digest:
    // the coder is told it, and the policy admits exactly that reference for the run container, never a prefix and never
    // another digest or tag of the same repository. The digest below is a placeholder: 64 times `a`.
    let r = t.render(tagged());
    t.check(
        "workspace image: off by default, nothing of it renders",
        r.lacks("RUN_POD_WORKSPACE_IMAGE|workspace_image|workspaceImage|pinned workspace image"),
    );
    let r = t.render(with_run_pods());
    t.check(
        "workspace image: run pods on and no value, nothing of it renders",
        r.lacks("RUN_POD_WORKSPACE_IMAGE|workspace_image|pinned workspace image"),
    );
    t.check(
        "workspace image: ... and the run-pods render is unchanged",
        r.is_golden("run-pods"),
    );
    let r = t.render(
        tagged()
            .set("runPods.enabled=false")
            .set(&format!("runPods.workspaceImage={WS_IMAGE}")),
    );
    t.check(
        "workspace image: run pods off renders nothing of it, even with a value",
        r.lacks("RUN_POD_WORKSPACE_IMAGE|workspace_image|pinned workspace image"),
    );

    let r = t.render(with_run_pods().set(&format!("runPods.workspaceImage={WS_IMAGE}")));
    t.check(
        "workspace image: RUN_POD_WORKSPACE_IMAGE is the value",
        r.sts().env_value("RUN_POD_WORKSPACE_IMAGE") == WS_IMAGE,
    );
    t.check(
        "workspace image: ... rendered once",
        r.count("name: RUN_POD_WORKSPACE_IMAGE") == 1,
    );
    t.check(
        "workspace image: the policy admits that reference for the run container alone",
        r.policy()
            .contains(&format!("(c.name == 'run' && (c.image == '{WS_IMAGE}'))")),
    );
    t.check("workspace image: ... as an exact match, never a prefix (no startsWith without a repository prefix)", r.policy().lacks_text("startsWith"));
    t.check(
        "workspace image: ... and another digest of the same repository is not in the policy",
        r.policy()
            .lacks_text("registry.example/team/workspace@sha256:bbbb"),
    );
    t.check("workspace image: the exact list is unchanged, so the init containers keep it", r.policy().contains("c.image in ['ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-6fde59f@sha256:ace24c9e635e3561a72f45a8ece787e200178dee241eee7dc9332d65db850eb7', 'ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234']"));
    t.check(
        "workspace image: ... and the image is not in the exact list",
        r.policy().lacks_text(&format!("'{WS_IMAGE}'] ")),
    );
    t.check(
        "workspace image: the template (the run pod the coder starts from) does not name it",
        r.run_pod().lacks("registry.example/team/workspace"),
    );
    let r = t.render(
        with_run_pods()
            .set(&format!("runPods.workspaceImage={WS_IMAGE}"))
            .set("runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}"),
    );
    t.check(
        "workspace image: beside a repository prefix, both are admitted for the run container",
        r.policy().contains(&format!(
            "(c.name == 'run' && (c.image == '{WS_IMAGE}' || c.image.startsWith('ghcr.io/acme/')))"
        )),
    );
    let r = t.render(with_run_pods().set(&format!("runPods.workspaceImage=  {WS_IMAGE}  ")));
    t.check(
        "workspace image: white space around the value is trimmed",
        r.sts().env_value("RUN_POD_WORKSPACE_IMAGE") == WS_IMAGE,
    );
    let r = t.render(
        with_run_pods()
            .set("config.role=control-plane")
            .set(&format!("runPods.workspaceImage={WS_IMAGE}")),
    );
    t.check(
        "workspace image: a control plane gets none of it",
        r.lacks("RUN_POD_WORKSPACE_IMAGE|workspace_image"),
    );
    let r = t.render(
        with_run_pods()
            .set("topology=split")
            .set(&format!("runPods.workspaceImage={WS_IMAGE}")),
    );
    t.check(
        "workspace image: split, the worker has it",
        r.sts().has("name: RUN_POD_WORKSPACE_IMAGE"),
    );
    t.check(
        "workspace image: split, the front has none",
        r.doc("Deployment")
            .lacks("RUN_POD_WORKSPACE_IMAGE|workspace_image"),
    );
    let hex = WS_DIGEST.trim_start_matches("sha256:");
    for bad in &["registry.example/team/workspace:1.0".to_string(), format!("registry.example/team/workspace:1.0@{WS_DIGEST}"), "registry.example/team/workspace@sha256:abc".to_string(), format!("{WS_IMAGE}@x"), format!("registry.example/team/workspace@SHA256:{hex}"), "registry.example/team/workspace@sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(), format!("registry.example/${{TEAM}}/workspace@{WS_DIGEST}"), format!("registry.example/team/work space@{WS_DIGEST}"), format!("registry.example//workspace@{WS_DIGEST}"), format!("@{WS_DIGEST}"), format!("registry.example/team/@{WS_DIGEST}"), "registry.example/team/workspace".to_string()] {
t.refused(&format!("workspace image: {bad} is refused (a tag can move)"), with_run_pods().string(&format!("runPods.workspaceImage={bad}")));
}
    t.renders(
        "workspace image: a registry port is not a tag",
        with_run_pods().set(&format!(
            "runPods.workspaceImage=registry.example:5000/team/workspace@{WS_DIGEST}"
        )),
    );
    t.refused(
        "workspace image: config.extraEnv may not set RUN_POD_WORKSPACE_IMAGE with a value",
        with_run_pods()
            .set(&format!("runPods.workspaceImage={WS_IMAGE}"))
            .string("config.extraEnv.RUN_POD_WORKSPACE_IMAGE=x"),
    );
}
