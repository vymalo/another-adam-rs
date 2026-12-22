// The chart push of release.yml, without a registry: the `run:` block of the `publish` job's step `chart`, read from the
// workflow itself, with a stub `helm`, `cosign`, `cargo` and `sleep` first in PATH.
// `node --test "tools/release/test/*.test.mjs"` (ci.yml job `release-tools`, on every pull request).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";

// No YAML parser is installed in the job that runs this, so the block is cut out by its indentation: jobs at two spaces,
// steps at six, a `run: |` body at ten. Anything not found fails the test.
function chartStep() {
  const workflow = readFileSync(new URL("../../../.github/workflows/release.yml", import.meta.url), "utf8");
  const [, job] = workflow.match(/^  publish:\n((?:(?:    .*)?\n)+)/m) ?? [];
  assert.ok(job, "release.yml has no `publish` job");
  const steps = job.split(/^      - /m).filter((step) => /^        id: chart$/m.test(step));
  assert.equal(steps.length, 1, "the `publish` job has no single step with id `chart`");
  const [, block] = steps[0].match(/^        run: \|\n((?:(?: {10}.*)?\n)+)/m) ?? [];
  assert.ok(block, "the step `chart` has no `run: |` block");
  const run = block.replace(/^ {10}/gm, "");
  assert.ok(!run.includes("${{"), "the step's run block holds an expression this test cannot fill in");
  return run;
}

const script = chartStep();
const digest = `sha256:${"a".repeat(64)}`;
const absent = { status: 3 };
const published = { status: 0, out: `${digest}\n` };
const broken = { status: 1, err: "registry-digest: o/charts/coder:1.2.3 answered HTTP 503\n" };
const pushed = { status: 0, err: `Pushed: ghcr.io/o/charts/coder:1.2.3\nDigest: ${digest}\n` };
// The line GHCR gave, with another digest.
const lag = { status: 1, err: `Error: failed to perform "Tag" on destination: sha256:${"b".repeat(64)}: not found\n` };

// Answers each `cargo xtask release registry-digest` and `helm push` with the next entry of its list; the last repeats.
const stub = `#!/usr/bin/env node
const fs = require("node:fs");
const path = require("node:path");
const tool = path.basename(process.argv[1]);
const args = process.argv.slice(2);
if (tool === "helm" && args[0] === "registry") process.exit(0);
const state = JSON.parse(fs.readFileSync(process.env.STUB_STATE, "utf8"));
const call = tool === "helm" ? "push" : tool === "cargo" ? "lookup" : "signature";
if (tool === "cargo" && args.slice(0, 3).join(" ") !== "xtask release registry-digest") process.exit(64);
state.calls.push(call);
const answers = state.answers[call];
const answer = answers.length > 1 ? answers.shift() : answers[0];
fs.writeFileSync(process.env.STUB_STATE, JSON.stringify(state));
process.stdout.write(answer.out ?? "");
process.stderr.write(answer.err ?? "");
process.exitCode = answer.status;
`;

function run({ lookup = [absent, published], push = [pushed], signature = [{ status: 1 }] } = {}) {
  const root = mkdtempSync(join(tmpdir(), "push-chart-"));
  try {
    const state = join(root, "state.json");
    writeFileSync(state, JSON.stringify({ answers: { lookup, push, signature }, calls: [] }));
    const bin = join(root, "bin");
    mkdirSync(bin);
    for (const tool of ["helm", "cosign", "cargo"]) writeFileSync(join(bin, tool), stub, { mode: 0o755 });
    writeFileSync(join(bin, "sleep"), '#!/bin/sh\necho "$1" >> "$STUB_SLEEPS"\n', { mode: 0o755 });
    const files = Object.fromEntries(["sleeps", "output", "step.sh"].map((f) => [f, join(root, f)]));
    for (const file of Object.values(files)) writeFileSync(file, "");
    writeFileSync(files["step.sh"], script);
    // `bash -e {0}` is how the runner starts a `run:` block on Linux.
    const result = spawnSync("bash", ["-e", files["step.sh"]], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}${delimiter}${process.env.PATH}`,
        GHCR_USER: "someone",
        GHCR_TOKEN: "test-only",
        CHART: "ghcr.io/o/charts/coder",
        CHART_REPO: "oci://ghcr.io/o/charts",
        VERSION: "1.2.3",
        RUNNER_TEMP: root,
        GITHUB_OUTPUT: files.output,
        STUB_STATE: state,
        STUB_SLEEPS: files.sleeps,
      },
    });
    const lines = (file) => readFileSync(file, "utf8").split("\n").filter(Boolean);
    const { calls } = JSON.parse(readFileSync(state, "utf8"));
    const count = (name) => calls.filter((c) => c === name).length;
    return {
      status: result.status,
      log: result.stdout + result.stderr,
      calls,
      pushes: count("push"),
      lookups: count("lookup"),
      output: lines(files.output),
      waits: lines(files.sleeps).map(Number),
    };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const signsTheDigest = (result) => {
  assert.equal(result.status, 0, result.log);
  assert.deepEqual(result.output, [`digest=${digest}`], result.log);
};
// A run that stops records no digest, so the signing step never gets one.
const stops = (result) => {
  assert.notEqual(result.status, 0, result.log);
  assert.deepEqual(result.output, [], result.log);
};

test("a chart that is not published is pushed once, and its digest is handed to the signing step", () => {
  const result = run();
  signsTheDigest(result);
  assert.equal(result.pushes, 1);
  assert.deepEqual(result.waits, []);
});

test("a registry that does not yet see what it stored is asked again, then pushed to again", () => {
  const result = run({ lookup: [absent, absent, published], push: [lag, pushed] });
  signsTheDigest(result);
  assert.deepEqual(result.calls, ["lookup", "push", "lookup", "push", "lookup"]);
  assert.deepEqual(result.waits, [4]);
});

test("the wait is bounded: five pushes, then it fails", () => {
  const result = run({ lookup: [absent], push: [lag] });
  stops(result);
  assert.equal(result.pushes, 5);
  assert.deepEqual(result.waits, [4, 8, 16, 32]);
  assert.match(result.log, /::error::.*still not tagged after 5 tries/);
});

test("any other failure of the push stops at once, with helm's output", () => {
  for (const err of [
    "Error: unexpected status from POST request: 403 Forbidden: denied: permission_denied\n",
    `Error: failed to perform "Push" on destination: sha256:${"b".repeat(64)}: not found\n`,
    'Error: failed to perform "Tag" on destination: unauthorized\n',
    "Error: repository not found\n",
  ]) {
    const result = run({ push: [{ status: 1, err }, pushed] });
    stops(result);
    assert.equal(result.pushes, 1, err);
    assert.deepEqual(result.waits, [], err);
    assert.ok(result.log.includes(err), err);
  }
});

test("published after a failed tag: not pushed over, and this run's push does not trip the signed rule", () => {
  const result = run({ lookup: [absent, published], push: [lag], signature: [{ status: 0 }] });
  signsTheDigest(result);
  assert.deepEqual(result.calls, ["lookup", "push", "lookup"]);
});

test("the digest read after a push waits for the registry too", () => {
  const result = run({ lookup: [absent, absent, absent, published] });
  signsTheDigest(result);
  assert.equal(result.pushes, 1);
  assert.deepEqual(result.waits, [4, 8]);
});

test("a pushed version the registry never resolves fails after five reads", () => {
  const result = run({ lookup: [absent] });
  stops(result);
  assert.equal(result.pushes, 1);
  assert.equal(result.lookups, 6);
  assert.deepEqual(result.waits, [4, 8, 16, 32]);
});

test("a registry that cannot be asked stops the run: at the start, between two pushes, after a push", () => {
  for (const [scenario, pushes] of [
    [{ lookup: [broken] }, 0],
    [{ lookup: [absent, broken], push: [lag] }, 1],
    [{ lookup: [absent, broken] }, 1],
  ]) {
    const result = run(scenario);
    stops(result);
    assert.equal(result.pushes, pushes, result.log);
    assert.match(result.log, /could not tell whether/);
  }
});

test("already published when the step starts: signed stops, unsigned is signed with no push", () => {
  const signed = run({ lookup: [published], signature: [{ status: 0 }] });
  stops(signed);
  assert.equal(signed.pushes, 0);
  assert.match(signed.log, /already published and signed/);
  const unsigned = run({ lookup: [published] });
  signsTheDigest(unsigned);
  assert.equal(unsigned.pushes, 0);
});
