//! A git mirror for each person (issue 122, ADR 0041 amendment): two people on one repository, each run pod mounts only
//! its own person's mirror. The coder makes the `subPath` mounts of a run pod at run time, from each slot's mirror path
//! (adam-env-kubernetes `WorkspaceMounts`); the chart's template mounts the volume whole and the coder narrows it. So this
//! seeds the volume as the coder leaves it with `PERSON_MODE` on, makes the pod of each person's run from the chart's own
//! template with the mounts the coder plans, as the coder's ServiceAccount (the admission policy applies), and looks at
//! what each pod can see. What it proves, on a real cluster:
//!
//! * the two people's mirrors are `git/p-<label>/example.test/o/r.git`, and the label computed here (SHA-256 of a domain,
//!   a zero byte and the pseudonym, base64url) is the one the coder's code names (the cluster test asks
//!   `RepoLocation::mirror_relative_in`);
//! * the pod of each run lists only its own person's directory under `git/`, and in its mirror's `worktrees/` only its own
//!   slot's directory; nothing of the other person's directory, mirror, worktree directory, files or `meta/`;
//! * the other person's unpushed branch and commit are in no ref or object of the mirror a pod mounts (the control: its own
//!   commit is), and the mirror is read-only;
//! * a run with no verified person is refused (`NoPerson`) before any directory is made, and the volume holds no third
//!   person's directory afterwards.
//!
//! Not proved: the coder itself (it needs a database and a model; the mounts are planned here with the coder's own
//! `WorkspaceMounts::plan` from paths the coder's own naming gives), and the git sandbox, which reads the whole volume.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::kube::{Kube, WORK_CLAIM, image, ok, plain_pod, require_image, say, tail, with_claim};
use super::run_pods::{cluster_test, seed_identity};
use crate::util::TempDir;

/// Made-up pseudonyms (test-only): 43 characters of base64url, as `sub` of a verified assertion is.
const PSEUDONYMS: [&str; 2] = [
    "ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    "bob-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
];
const POD: &str = "seed-people";

/// One mirror for each person, a worktree and an unpushed commit in each.
const SEED: &str = r#"
rm -rf /work/git/p-* /work/workspaces/kind-person-* /tmp/seed
git init -q -b main /tmp/seed
cd /tmp/seed
echo hi > README.md
git add README.md
git commit -qm seed
seed() { # seed <label> <run> <slot> <prefix>
  mirror=/work/git/$1/example.test/o/r.git
  mkdir -p "/work/git/$1/example.test/o" "/work/workspaces/$2"
  git init -q --bare -b main "$mirror"
  git -C /tmp/seed push -q "$mirror" main
  cd "$mirror"
  git branch --no-track "agent/$2" main
  git worktree add -q "/work/workspaces/$2/$3" "agent/$2"
  cd "/work/workspaces/$2/$3"
  echo "private work of $2" > private.txt
  git add private.txt
  git commit -qm "unpushed work of $2"
  echo "$4_ADMIN=$(sed -n "s/^gitdir: //p" .git)"
  echo "$4_COMMIT=$(git rev-parse HEAD)"
}
seed "$LABEL_A" kind-person-a ada-r A
seed "$LABEL_B" kind-person-b bob-r B
"#;

/// Base64url without padding.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    bytes
        .chunks(3)
        .flat_map(|chunk| {
            let at = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
            let bits = at(0) << 16 | at(1) << 8 | at(2);
            (0..=chunk.len()).map(move |i| {
                let six = bits >> (18 - 6 * i) & 63;
                char::from(ALPHABET[six as usize])
            })
        })
        .collect()
}

/// The label of a person's directory, computed here and not by the coder's code, so that the two can disagree.
fn label_of(pseudonym: &str) -> String {
    let digest = Sha256::new()
        .chain_update(b"adam-rs/mirror-person/v1\0")
        .chain_update(pseudonym)
        .finalize();
    format!("p-{}", base64url(&digest))
}

pub fn run() -> Result<()> {
    let kube = Kube::from_env();
    check(&kube).inspect_err(|_| kube.show_pods())
}

fn check(kube: &Kube) -> Result<()> {
    let work = TempDir::new("person-mirrors")?;
    let image = image();
    require_image(&image)?;
    for thing in [["pvc", WORK_CLAIM], ["configmap", "coder-run-pod"]] {
        kube.run(&["get", thing[0], thing[1], "-o", "name"])
            .context("run `cargo xtask cluster run-pods` first, on the same cluster")?;
    }

    let labels = PSEUDONYMS.map(label_of);
    if labels[0] == labels[1] {
        bail!("two people have one label");
    }
    if PSEUDONYMS
        .iter()
        .any(|p| labels.iter().any(|l| l.contains(p)))
    {
        bail!("a label holds a pseudonym");
    }
    say(format!("the two labels: {} and {}", labels[0], labels[1]));

    say(
        "the volume as the coder leaves it with PERSON_MODE on: one mirror for each person, a worktree and an unpushed commit in each",
    );
    kube.delete_pods(&[POD])?;
    let mut pod = plain_pod(POD, "seed", &image, &["sleep", "600"]);
    pod["spec"]["containers"][0]["env"] = json!([
        {"name": "LABEL_A", "value": labels[0]},
        {"name": "LABEL_B", "value": labels[1]},
    ]);
    kube.apply_object(&with_claim(pod, WORK_CLAIM, "/work"))?;
    kube.wait_ready(POD, 180)?;
    let seeded = kube.exec(POD, "seed", &["sh", "-c", &seed_identity(SEED)])?;
    if !seeded.success() {
        bail!(
            "the volume could not be seeded: {}",
            tail(&seeded.combined(), 700)
        );
    }
    let said: BTreeMap<&str, &str> = seeded
        .stdout
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let mut env = Vec::new();
    for ((letter, label), pseudonym) in ["A", "B"].iter().zip(&labels).zip(PSEUDONYMS) {
        let get = |what: &str| said.get(format!("{letter}_{what}").as_str()).copied();
        let (Some(admin), Some(commit)) = (get("ADMIN"), get("COMMIT")) else {
            bail!(
                "the seed did not say the worktree's directory and the commit of person {letter}"
            );
        };
        let worktrees = format!("/work/git/{label}/example.test/o/r.git/worktrees/");
        if admin.strip_prefix(&worktrees).is_none_or(str::is_empty) {
            bail!("unexpected worktree directory: {admin}");
        }
        for (what, value) in [
            ("PSEUDONYM", pseudonym),
            ("ADMIN", admin),
            ("COMMIT", commit),
        ] {
            env.push((
                format!("ADAM_TEST_KUBE_PERSON_{letter}_{what}"),
                value.to_string(),
            ));
        }
    }
    ok(format!(
        "two mirrors of one repository, under {} and {}",
        labels[0], labels[1]
    ));

    // The quota counts every pod of the namespace that is a run pod: wait until the earlier ones are gone.
    kube.wait_for_quota()?;
    say(
        "the cluster test: a pod for each person's run, what each can see, and a run with no person",
    );
    let coder = kube.as_coder(work.path())?;
    let only = [
        "person_mirrors_against_a_real_cluster",
        "--",
        "--nocapture",
        "--exact",
    ];
    let test = cluster_test(kube, &coder, work.path(), &env)?.args(only);
    test.run()
        .context("the cluster test of the person mirrors failed")?;
    ok("each run pod saw only its own person's mirror, and a run with no person was refused");

    say("the volume holds the two people's directories and no third");
    let listed = kube.exec(POD, "seed", &["ls", "/work/git"])?;
    let mut people: Vec<&str> = listed
        .stdout
        .split_whitespace()
        .filter(|name| name.starts_with("p-"))
        .collect();
    people.sort_unstable();
    let mut want = labels.each_ref().map(String::as_str);
    want.sort_unstable();
    if people != want {
        bail!("the volume's person directories are not exactly the two seeded: {people:?}");
    }
    ok(format!("git/ holds {} and {} only", labels[0], labels[1]));
    kube.delete_pods(&[POD])?;

    say("the person mirror check passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_has_no_padding_and_its_own_two_characters() {
        let cases: [(&[u8], &str); 5] = [
            (b"", ""),
            (b"f", "Zg"),
            (b"fo", "Zm8"),
            (b"foo", "Zm9v"),
            (&[0xfb, 0xff, 0xfe], "-__-"),
        ];
        for (bytes, want) in cases {
            assert_eq!(base64url(bytes), want);
        }
    }

    #[test]
    fn the_label_is_what_python_computes() {
        assert_eq!(
            label_of(PSEUDONYMS[0]),
            "p-5ya6L2J-aQQQFUW8UuK77C5ciBitpdJhMhh8Z6g28wM"
        );
    }
}
