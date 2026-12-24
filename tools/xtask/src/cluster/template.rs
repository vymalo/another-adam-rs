//! The chart's objects for run pods, and run pods made from its template as the coder makes them (ADR 0019).
//!
//! The template is text here, not YAML: a change is one marker replaced, and a marker that is not there exactly once is an
//! error, so a check never runs on a pod that is not what it says.

use anyhow::{Result, bail};
use regex::Regex;

use super::kube::WORK_CLAIM;
use crate::chart::values::{Values, in_namespace};

/// Replaces a marker that must be there exactly once.
pub fn replace_once(text: &str, marker: &str, with: &str) -> Result<String> {
    match text.matches(marker).count() {
        1 => Ok(text.replacen(marker, with, 1)),
        n => bail!("the pod template has {n} times, not once: {marker:?}"),
    }
}

/// Adds text after a marker that must be there exactly once.
pub fn insert_after(text: &str, marker: &str, add: &str) -> Result<String> {
    replace_once(text, marker, &format!("{marker}{add}"))
}

/// A run pod: the template with the name and the labels the coder fills in, and a subPath on the mount of the work
/// volume (the coder replaces the whole mount by mounts with a subPath, ADR 0041, and the admission policy requires one).
pub fn run_pod(template: &str, name: &str) -> Result<String> {
    let labels = format!(
        "    app.kubernetes.io/managed-by: adam-agent\n    app.kubernetes.io/instance: coder\n    adam.vymalo.com/run: {name}\n"
    );
    let named = replace_once(
        template,
        "metadata:\n  labels:\n",
        &format!("metadata:\n  name: {name}\n  labels:\n{labels}"),
    )?;
    insert_after(
        &named,
        "        - name: work\n          mountPath: /work\n",
        &format!("          subPath: {name}\n"),
    )
}

/// Changes the image of one container.
pub fn with_image(pod: &str, container: &str, image: &str) -> Result<String> {
    let line = Regex::new(&format!(
        r"(?m)^(\s*- name: {}\n\s*image: )\S+$",
        regex::escape(container)
    ))?;
    if line.find_iter(pod).count() != 1 {
        bail!("the pod template has no single container {container} with an image");
    }
    Ok(line
        .replace(pod, |found: &regex::Captures<'_>| {
            format!("{}\"{image}\"", &found[1])
        })
        .into_owned())
}

/// The chart with run pods on, whose image and the coder's are both `repository:tag`.
pub fn values(namespace: &str, repository: &str, tag: &str) -> Values {
    in_namespace(namespace)
        .set(&format!("image.repository={repository}"))
        .set(&format!("image.tag={tag}"))
        .set("runPods.enabled=true")
        .set(&format!("runPods.image.repository={repository}"))
        .set(&format!("runPods.image.tag={tag}"))
        .set("runPods.image.digest=")
        .set("runPods.image.pullPolicy=IfNotPresent")
        .set("workspace.placement=shared")
        .set(&format!(
            "workspace.sharedVolume.existingClaim={WORK_CLAIM}"
        ))
}

/// The objects of a render that `keep` wants, by their kind and name.
pub fn objects(render: &str, keep: impl Fn(&str, &str) -> bool) -> String {
    let separator = Regex::new(r"(?m)^---\s*$").expect("fixed");
    let kind = Regex::new(r"(?m)^kind: (\S+)$").expect("fixed");
    let name = Regex::new(r"(?m)^  name: (\S+)$").expect("fixed");
    let first = |pattern: &Regex, doc: &str| {
        pattern
            .captures(doc)
            .map(|c| c[1].to_string())
            .unwrap_or_default()
    };
    separator
        .split(render)
        .filter(|doc| keep(&first(&kind, doc), &first(&name, doc)))
        .collect::<Vec<_>>()
        .join("---\n")
}

/// The kinds of the run pods' own objects. The coder itself, its database and its ExternalSecret are not under test.
pub fn is_run_pod_kind(kind: &str) -> bool {
    [
        "ServiceAccount",
        "Role",
        "RoleBinding",
        "PriorityClass",
        "ResourceQuota",
        "ValidatingAdmissionPolicy",
        "ValidatingAdmissionPolicyBinding",
        "ConfigMap",
    ]
    .contains(&kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "apiVersion: v1\nmetadata:\n  labels:\n    a: b\nspec:\n  containers:\n    - name: run\n      image: x:1\n      volumeMounts:\n        - name: work\n          mountPath: /work\n  initContainers:\n    - name: tools\n      image: y:1\n";

    #[test]
    fn a_run_pod_has_its_name_and_a_sub_path() {
        let pod = run_pod(TEMPLATE, "p1").unwrap();
        assert!(pod.contains(
            "metadata:\n  name: p1\n  labels:\n    app.kubernetes.io/managed-by: adam-agent\n"
        ));
        assert!(pod.contains("mountPath: /work\n          subPath: p1\n"));
        assert!(run_pod(&pod, "p2").is_err(), "it is no template any more");
    }

    #[test]
    fn only_the_named_container_gets_the_image() {
        let pod = with_image(TEMPLATE, "tools", "z@sha256:0").unwrap();
        assert!(pod.contains("image: x:1\n") && pod.contains("image: \"z@sha256:0\"\n"));
        assert!(with_image(TEMPLATE, "other", "z").is_err());
    }

    #[test]
    fn the_objects_are_picked_by_kind_and_name() {
        let render = "---\nkind: Role\nmetadata:\n  name: a\n---\nkind: Service\nmetadata:\n  name: b-egress\n---\nkind: Service\nmetadata:\n  name: b\n";
        let kept = objects(render, |kind, name| {
            is_run_pod_kind(kind) || name.ends_with("-egress")
        });
        assert!(kept.contains("name: a\n") && kept.contains("name: b-egress\n"));
        assert!(!kept.contains("name: b\n"));
    }
}
