#!/bin/sh
# A git mirror for each person (issue 122, ADR 0041 amendment): two people on one repository, each run pod mounts only its
# own person's mirror. The coder makes the `subPath` mounts of a run pod at run time, from each slot's mirror path
# (adam-env-kubernetes `WorkspaceMounts`); the chart's template mounts the volume whole and the coder narrows it. So this
# scenario seeds the volume as the coder leaves it with `PERSON_MODE` on, makes the pod of each person's run from the chart's
# own template with the mounts the coder plans, as the coder's ServiceAccount (the admission policy applies), and looks at what
# each pod can see.
#
# What it proves, on a real cluster:
#   * the two people's mirrors are `git/p-<label>/example.test/o/r.git`, and the label the script computes on its own (SHA-256
#     of a domain, a zero byte and the pseudonym, base64url) is the one the coder's code names (the cluster test asks
#     `RepoLocation::mirror_relative_in`);
#   * the pod of each run lists only its own person's directory under `git/`, and in its mirror's `worktrees/` only its own
#     slot's directory; nothing of the other person's directory, mirror, worktree directory, files or `meta/`;
#   * the other person's unpushed branch and commit are in no ref or object of the mirror a pod mounts (the control: its own
#     commit is), and the mirror is read-only;
#   * a run with no verified person is refused (`NoPerson`) before any directory is made, and the volume holds no third
#     person's directory afterwards.
#
# Not proved: the coder itself (it needs a database and a model; the mounts are planned here with the coder's own
# `WorkspaceMounts::plan` from paths the coder's own naming gives), and the git sandbox, which still reads the whole volume.
#
# Prerequisites, as for deploy/coder/tests/kind-cache-isolation.sh: a kind cluster of Kubernetes 1.37 or later that kubectl
# points at, with the namespace, the claim `work-test`, the chart's run-pod objects and the image adam-run-test:ci, which
# deploy/coder/tests/kind-run-pods.sh makes. Run it after that script, on the same cluster:
#
#   sh deploy/coder/tests/kind-run-pods.sh
#   sh deploy/coder/tests/kind-person-mirrors.sh        (from the repository root)
#
# NAMESPACE, IMAGE and TAG can be set. Needs kubectl, python3, docker and cargo. The pseudonyms are made up and test-only.
set -eu

namespace=${NAMESPACE:-coder-ns}
image=${IMAGE:-adam-run-test}
tag=${TAG:-ci}
# Made-up pseudonyms (test-only): 43 characters of base64url, as `sub` of a verified assertion is.
pseudonym_a=ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
pseudonym_b=bob-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

say() { printf '== %s\n' "$*"; }
ok() { printf 'ok   %s\n' "$*"; }
die() {
  printf 'FAIL %s\n' "$*" >&2
  kubectl get pods -n "$namespace" -o wide || true
  kubectl get events -n "$namespace" --sort-by=.lastTimestamp | tail -n 30 || true
  exit 1
}

docker image inspect "$image:$tag" >/dev/null 2>&1 \
  || die "the image $image:$tag is not built: run deploy/coder/tests/kind-run-pods.sh first (it builds and loads it)"
kubectl get pvc work-test -n "$namespace" >/dev/null 2>&1 \
  || die "the claim work-test is not there: run deploy/coder/tests/kind-run-pods.sh first"
kubectl get configmap coder-run-pod -n "$namespace" >/dev/null 2>&1 \
  || die "the chart's run pod template is not applied: run deploy/coder/tests/kind-run-pods.sh first"

# The label of a person's directory, computed here and not by the coder's code, so that the two can disagree.
label_of() {
  python3 - "$1" <<'PY'
import base64, hashlib, sys
digest = hashlib.sha256(b"adam-rs/mirror-person/v1\0" + sys.argv[1].encode()).digest()
print("p-" + base64.urlsafe_b64encode(digest).decode().rstrip("="))
PY
}
label_a=$(label_of "$pseudonym_a")
label_b=$(label_of "$pseudonym_b")
[ "$label_a" != "$label_b" ] || die "two people have one label"
case "$label_a$label_b" in *"$pseudonym_a"* | *"$pseudonym_b"*) die "a label holds a pseudonym" ;; esac
say "the two labels: $label_a and $label_b"

say "the volume as the coder leaves it with PERSON_MODE on: one mirror for each person, a worktree and an unpushed commit in each"
# shellcheck disable=SC2016  # the variables of this script are the pod's to expand
seed_script='set -eu
export HOME=/tmp GIT_CONFIG_GLOBAL=/dev/null GIT_AUTHOR_NAME=seed GIT_AUTHOR_EMAIL=seed@example.test GIT_COMMITTER_NAME=seed GIT_COMMITTER_EMAIL=seed@example.test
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
seed "$LABEL_B" kind-person-b bob-r B'
kubectl delete pod seed-people -n "$namespace" --ignore-not-found --wait=true >/dev/null
kubectl apply -n "$namespace" -f - >/dev/null <<YAML
apiVersion: v1
kind: Pod
metadata:
  name: seed-people
spec:
  terminationGracePeriodSeconds: 1
  automountServiceAccountToken: false
  securityContext: {runAsUser: 10001, runAsGroup: 10001, runAsNonRoot: true, fsGroup: 10001}
  containers:
    - name: seed
      image: $image:$tag
      imagePullPolicy: IfNotPresent
      command: [sleep, "600"]
      env:
        - {name: LABEL_A, value: "$label_a"}
        - {name: LABEL_B, value: "$label_b"}
      volumeMounts:
        - {name: work, mountPath: /work}
  volumes:
    - name: work
      persistentVolumeClaim: {claimName: work-test}
YAML
kubectl wait pod/seed-people -n "$namespace" --for=condition=Ready --timeout=180s >/dev/null \
  || die "the seed pod did not become ready"
kubectl exec -n "$namespace" seed-people -- sh -c "$seed_script" > "$work/seed.out" \
  || { cat "$work/seed.out" >&2; die "the volume could not be seeded"; }
eval "$(grep -E '^[AB]_(ADMIN|COMMIT)=[-A-Za-z0-9_./]+$' "$work/seed.out")"
case "$A_ADMIN" in "/work/git/$label_a/example.test/o/r.git/worktrees/"?*) ;; *) die "unexpected worktree directory: $A_ADMIN" ;; esac
case "$B_ADMIN" in "/work/git/$label_b/example.test/o/r.git/worktrees/"?*) ;; *) die "unexpected worktree directory: $B_ADMIN" ;; esac
ok "two mirrors of one repository, under $label_a and $label_b"

say "a kubeconfig for the coder's ServiceAccount (the admission policy is matched to it)"
token=$(kubectl create token coder -n "$namespace" --duration=1h)
server=$(kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}')
ca=$(kubectl config view --raw --minify -o jsonpath='{.clusters[0].cluster.certificate-authority-data}')
cat > "$work/kubeconfig" <<YAML
apiVersion: v1
kind: Config
clusters:
  - name: test
    cluster:
      server: $server
      certificate-authority-data: $ca
users:
  - name: coder
    user:
      token: $token
contexts:
  - name: test
    context: {cluster: test, user: coder, namespace: $namespace}
current-context: test
YAML
kubectl get configmap coder-run-pod -n "$namespace" -o jsonpath='{.data.pod\.yaml}' > "$work/pod.yaml"

# The quota counts every pod of the namespace: wait until the earlier scripts' pods are gone.
tries=0
until [ "$(kubectl get resourcequota coder-run-pods -n "$namespace" -o jsonpath='{.status.used.pods}')" = "0" ]; do
  tries=$((tries + 1))
  [ "$tries" -le 90 ] || die "the quota coder-run-pods still counts earlier pods after 180 s"
  sleep 2
done

say "the cluster test: a pod for each person's run, what each can see, and a run with no person"
ADAM_TEST_KUBECONFIG="$work/kubeconfig" \
ADAM_TEST_KUBE_TEMPLATE="$work/pod.yaml" \
ADAM_TEST_KUBE_NAMESPACE="$namespace" \
ADAM_TEST_KUBE_INSTANCE=coder \
ADAM_TEST_KUBE_WORKER=ci-0 \
ADAM_TEST_KUBE_PERSON_A_PSEUDONYM="$pseudonym_a" \
ADAM_TEST_KUBE_PERSON_A_ADMIN="$A_ADMIN" \
ADAM_TEST_KUBE_PERSON_A_COMMIT="$A_COMMIT" \
ADAM_TEST_KUBE_PERSON_B_PSEUDONYM="$pseudonym_b" \
ADAM_TEST_KUBE_PERSON_B_ADMIN="$B_ADMIN" \
ADAM_TEST_KUBE_PERSON_B_COMMIT="$B_COMMIT" \
ADAM_TEST_REQUIRE_KUBERNETES=1 \
  cargo test --locked -p adam-env-kubernetes --test cluster person_mirrors_against_a_real_cluster -- --nocapture --exact \
  || die "the cluster test of the person mirrors failed"
ok "each run pod saw only its own person's mirror, and a run with no person was refused"

say "the volume holds the two people's directories and no third"
kubectl exec -n "$namespace" seed-people -- sh -c 'ls /work/git | grep "^p-" | sort' > "$work/people.out"
printf '%s\n%s\n' "$label_a" "$label_b" | sort | cmp - "$work/people.out" \
  || die "the volume's person directories are not exactly the two seeded: $(cat "$work/people.out")"
ok "git/ holds $label_a and $label_b only"
kubectl delete pod seed-people -n "$namespace" --wait=true >/dev/null

say "the person mirror check passed"
