# Security policy

## Report a vulnerability privately

Use GitHub's private vulnerability reporting: the repository's **Security** tab, **Report a vulnerability**, or
<https://github.com/vymalo/another-adam-rs/security/advisories/new>.

**Do not open a public issue, pull request or discussion for a vulnerability.**

Include what is affected (crate, binary, chart or image, and the commit or tag). Say what an attacker can do and needs first (a bearer token, a task, access to a run's commands). Add steps or a proof of concept, and any fix you know. The easiest reproduction is the [local stack](docs/how-to/run-locally.md). Reproduce on your own machine or cluster. Do not test a deployment you do not own, or read or change other people's data.

## Scope

In scope: this repository's code, the coder image (it also carries `adam-agent`) and the Helm charts in `deploy/`. Of interest: a run reading or changing another run's files. Also a command reaching the coder's secrets, a way round the access tier, and a secret in a log or file. Report a third-party weakness to that project.

## Known limitations need no report

The limits of run-pod isolation and of local mode are known (ADR 0041, "Known limits, not built"). In local mode a command can read what the coder's container holds unless run pods are on. The `security` tickets on the [roadmap](ROADMAP.md) are known too. Send a fix or idea as an ordinary issue or pull request.

## Supported versions

Fixes land on `main`, and the coder image is rebuilt from it. No older branch is maintained.
