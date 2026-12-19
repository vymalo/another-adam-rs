# Roadmap: the evidence

For people: [Roadmap](../../../ROADMAP.md). This page is how to re-check each row and what it was checked against.
The page for people decides; this page never contradicts it.

## Checked against

`origin/main` at `2476af6a`, 2026-12-18, for the roadmap pages (release runs by `gh run list --workflow release.yml`, merges since 2026-12-13 by the closed pull requests API); the evidence rows below were last read on 2026-12-13, with the GitHub REST API for issues, releases,
tags and workflow runs. GraphQL is not available from a session.

## Evidence by row

| Row | Check | Seen on 2026-11-28 |
|---|---|---|
| Releases published | `gh api 'repos/vymalo/another-adam-rs/releases?per_page=10'`; `gh run list -R vymalo/another-adam-rs --workflow release.yml --limit 40` | releases `v0.27.0` (2026-12-08) back to `v0.19.1`; the `release` run passed on `v0.7.0` and on every tag from `v0.14.0` to `v0.25.0` except `v0.17.0` and `v0.19.0`, and failed on `v0.6.0`, `v0.8.0`, `v0.10.0`, `v0.12.0`, `v0.13.0`, `v0.17.0`, `v0.19.0`, `v0.26.0` and `v0.27.0` |
| The release run of `v0.25.0` | `gh run view 47779316109 -R vymalo/another-adam-rs --json jobs` | every job `success`, the four Homebrew install jobs and the tap proposal among them; the release holds four archives, `SHA256SUMS` and its `.sigstore.json` |
| The gate fails on `v0.26.0` and `v0.27.0` | `gh run view 47996441408 -R vymalo/another-adam-rs --json jobs` (and `48034842739`) | "the tag, its versions and coder.yml on its commit" `failure`; the other jobs `skipped` (`v0.26.0`); the GitHub release of `v0.27.0` has no assets. Read 2026-12-08: `v0.26.0`, coder.yml run 47996351181 failed at "Scan the image with Trivy" (HIGH tar CVEs in the workspace base image; #876 moved the pin); `v0.27.0`, job `adam-agent darwin amd64` failed with "The hosted runner lost communication with the server", so publish was skipped, 0 assets, Homebrew smoke failed on "no assets"; #887 gates the smoke on publish. Re-publishing is the owner's decision |
| Packages answer anonymously | `t=$(curl -s "https://ghcr.io/token?scope=repository:vymalo/another-adam-rs/<pkg>:pull" | sed 's/.*"token":"\([^"]*\)".*/\1/')`, then `curl -s -o /dev/null -w '%{http_code}' -I -H "Authorization: Bearer $t" -H 'Accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json' https://ghcr.io/v2/vymalo/another-adam-rs/<pkg>/manifests/<tag>` | `<pkg>` of `coder`, `agent` and `charts/coder`: `200` for `0.25.0` and `0.27.0`, `404` for `0.99.0`. A manifest only; no layer was pulled and no signature verified. `0.27.0` answered although its run failed; why was not read |
| `0.27.0` packages, again | the same anonymous manifest request, plus `sha256-<digest>.sig` | 2026-12-10: `coder`, `agent` and `charts/coder` at `0.27.0` answer `200`, and each `.sig` tag answers `200`. The release run still failed (no archives); re-publishing is the owner's decision |
| `0.28.0` release PR (#883) | `gh api repos/vymalo/another-adam-rs/pulls/883` | open and green on `f220c43` (2026-12-10); merged the same day, 09:45 UTC |
| Release run of `v0.35.0` (#954, 2026-12-13) | `gh run list -R vymalo/another-adam-rs --workflow release.yml --limit 4` | run `49154654335` `in_progress` when checked; `v0.32.0` (`48794091384`), `v0.33.0` (`48991497254`) and `v0.34.0` (`49094299031`) `success`. The run's end was not read |
| The engine on Windows (#783) | `cargo xtask check windows-check` (`PORTED`) and the `windows-check` and `windows-test` jobs in `.github/workflows/ci.yml` | 2026-12-19 (slice 11): `PORTED` adds `adam-code-tools` with its unit tests, and `windows-test` runs them. 2026-12-19 (slice 10): `PORTED` adds `adam-store-sqlite`; its lock is `File::try_lock` (`LockFileEx`) and `windows-test` runs its tests. 2026-12-19 (slice 9): a command runs in a Job Object on Windows; `windows-test` runs `adam-code-tools`' `windows_commands` test. 2026-12-19 (slice 8): `PORTED` adds `adam-engine`, checked with `--lib`; its tests run in `windows-test`. 2026-12-13: `PORTED` was `adam-owner-pipe adam-process-job adam-beneath-root adam-git-sandbox adam-workspace`. #783 closed 2026-12-13 (slices 5 to 7: #950 to #952). On 2026-12-10 at `be08a1bb`, `cargo +1.100.0 check -p adam-engine --target x86_64-pc-windows-msvc --locked` gave 33 errors in `adam-git-sandbox` and 50 more in `adam-workspace`. ADR 0114 (proposed, kept privately with the other ADRs) designs the backend |
| `v0.6.0` never published | `docs/how-to/releases.md` "What is not proven yet"; `.agents/docs/how-to/releases.md` | PostgreSQL 17 in the smoke test; a workflow runs from its tag's copy, so the tag cannot be repaired |
| #495 merged | `gh api repos/vymalo/another-adam-rs/issues/495 --jq .state` | `closed` (the date was not read) |
| #495 and #530 merged without CI | the owner's brief of 2026-11-28; `gh api repos/vymalo/another-adam-rs/commits/<sha>/check-runs` for `1ad5b49c` and `430718b3` | stated by the owner; check-runs not read |
| Homebrew path | the jobs of run `47779316109` (`v0.25.0`) | the four install jobs and "propose the Homebrew tap update" `success`. The tap's pull request was not found (the session had no access to the tap), and no `brew install` was run |
| Known defects | `gh api repos/vymalo/another-adam-rs/issues/N --jq '.state,.closed_at'` | #322 `closed` 2026-12-03, fixed by #772 (merged 2026-12-03, "a streamed tool call keeps the provider extra_content split across deltas"); #318 `closed` 2026-12-05 by the owner, with no linked commit, and `.agents/skills/adam-agent-folder/SKILL.md` line 51 now names `reasoning_effort` (#358 is linked from it); #249 fixed by this change, whose `cargo doc --workspace --no-deps` without `--all-features` found no `on_checkpoint` error on `4283418d` (the link is already a code span) but three unresolved `mcp_policy` links in `adam-engine`, now plain code spans |
| Rustdoc without features | `cargo xtask ci rustdoc` | builds the workspace twice with `-D warnings`, with `--all-features` and without; the `rustdoc` job of `ci.yml` runs it |
| Open issues | `gh api 'repos/vymalo/another-adam-rs/issues?state=open&per_page=100'` | the earlier list was read on 2026-11-28 (#445, #330, #322, #318, #284, #282, #278, #277, #275, #274, #249, #127, #123, #122, #121, #119, #102). On 2026-12-08 only these were read one by one: #102, #119, #121, #122, #123, #127 and #249 open; #318, #322 and #445 closed (#445 on 2026-12-01; its rows were re-checked on 2026-12-08: `crates/adam-core/src/turn/mod.rs:22-24` and `form.rs:2` say adam signs no model request (ADR 0104), `crates/adam-model/src/prompt.rs:239-241` keeps only a COSE envelope; #274, #275, #277, #278, #282 and #284 closed 2026-12-05 and 2026-12-06, and the code has what they asked for: `crates/adam-engine/src/engine.rs:395` (tier), `:207-228` (MCP, remote), `docs/reference/extensions.md:32,42`) |
| Open pull requests | `gh api 'repos/vymalo/another-adam-rs/pulls?state=open'` | #532 (every tool source declares its tools, ANR-1319), #531 (release), #487 (runs exported as training records, ADR 0087) |
| ADR statuses | the `Status:` line of each ADR, in the maintainers' private context repository | proposed: 0041 (amended), 0073, 0074, 0075; 0081 and 0082 accepted with slices open; 0086 accepted 2026-11-28, ports only; 0072 accepted 2026-12-12 (the owner), its first slice built |
| ADR 0082 slices | the table in the ADR | all built (checked in code 2026-12-10: PostgreSQL schema 14, SQLite 4) |
| Activity listener built | `docs/reference/environment.md` rows `ACTIVITY_LISTEN_ADDR` and `ACTIVITY_BEARER_TOKENS`; `crates/adam-service/src/activity.rs` | built; the README row said "not merged" and was corrected in this change. The revision route `GET /internal/activity/revision` (#962, 2026-12-13) is built too: `docs/reference/a2a-server.md`, and `openRuns` is a real count for every store since ANR-1575 (SQLite schema 5, PostgreSQL schema 15, MongoDB aggregation; `activity_counts_open_runs_by_epoch` in the testkit) |
| Hooks | the slice table of ADR 0050; `docs/reference/agent-files.md` `plugins:` | H1 to H9, H6a/b, P1 built; P2a (#517) built; H10 (`ExecHook`) and P3 (the chart's volume) built; the coder registers `audit` and the dev program vetoes every push (2026-12-13, `dev/hooks-e2e.sh`); H11 (a coder's snapshot plugin) not, and its design is an open question |
| Memory | the slice table of ADR 0081 | M1 and M2a built (#497, #521), M2b PostgreSQL built (*2026-11-28*, ANR-1292), M2c MongoDB built (*2026-11-28*, ANR-1293), M2d Redis built (*2026-11-28*, ANR-1294), M3 and M4 tools built (#528), M5b built (*2026-11-28*, ANR-1461: the coder serves a prepared repository's approved lessons after its `AGENTS.md`, by the audience `repository:<host>/<owner>/<name>`); M5's observer and M6 to M11 not |
| Spans | `git log --oneline` for ANR-1345 and ANR-1346 | #522 and #524 built; the rest of ADR 0075 not |
| Deploy risks | `docs/how-to/deploy-the-coder.md` "Known risks" | no backups; more than one worker never applied; `flock` on network volumes unverified |
| Nightly live tests skip | `.github/workflows/nightly.yml` header | each job runs only when its secrets exist |
| The crates by concern | `git log origin/main --oneline` for #891, #892, #894, #895; `ls crates/adam-lsp crates/adam-code-host-github` | merged 2026-12-09 and 10 (`d0aa291d`, `5013c102`, `be08a1bb`, `acc7d056`); `ci` green on `acc7d05` and `e61daac`. #894 removed the `github` feature of `adam-workspace` |
| The five rows asked for by a client's designs (2026-12-17) | `git grep -n -i approval origin/main -- crates/adam-a2a/src/extensions.rs`; `git grep -n "fn may_ask_person" origin/main -- crates/adam-llm-agent`; `git grep -n -il citation origin/main -- crates`; `git grep -n diff_stat origin/main -- crates`; `git show origin/main:crates/adam-questions/src/set.rs` (`QuestionOption`) | at `0ef10eff`: no approval in `adam-a2a`'s extensions; `may_ask_person` at `crates/adam-llm-agent/src/conversation/mod.rs:1793`; "citation" only in `adam-model-anthropic`'s wire types; `diff_stat` called only by its own crate's test; `QuestionOption` has `label`, `description`, `recommended`, `attachments` and `explore`, no code |
| Cards | `ANR-268` (ADR 0075), `ANR-1148` (ADR 0082), `ANR-1292` to `ANR-1294` (ADR 0081 adapters), `ANR-1203` (Homebrew), `ANR-1319` (open PR #532) | cited by the ADRs and the decisions; the board itself was not read |

## To update with a change

1. Move the row in `ROADMAP.md` and say what proves it. Never move a row down without a named proof.
2. Fix the README feature table where it disagrees; the two must agree.
3. `npm --prefix tools/docs-check ci && node tools/docs-check/check-docs.mjs`.

## Unverified

* That CI had not run on #495 and #530 (the owner's statement).
* That a release's signatures verify (`cosign verify` was not run), and that a layer pulls anonymously.
* Whether the Homebrew tap took the update.
* Cross-repository links: `another-adam-rs/docs/reference/roadmap.md` does not exist in this repository (the roadmap is
  `ROADMAP.md`, and the evidence page is `.agents/docs/reference/roadmap.md`). Any link to it from another repository
  is theirs to fix; none was read from here.
* The card ids of rows that say "no card yet": the board was not searched for them.
