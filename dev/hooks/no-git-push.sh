#!/bin/sh
# The dev stack's hook program (ADR 0050, slices P1 and P2): it speaks `adam-hooks/1` on stdio and
# refuses every way the coder has to push, so a task that would push stops at that call:
#
#   * `commit_and_push` and `publish_scratch`, the tools that push by themselves;
#   * `run_command` and `run`, when the command names `git` and `push` (or `send-pack`).
#
# `dev/hooks/hooks.json` declares it, `dev/compose.hooks.yaml` gives the coder that file
# (`ADAM_HOOKS_FILE`) and `HOOKS_ALLOW_PROGRAMS=true`, `cargo xtask dev e2e hooks` is the stack test and
# `crates/adam-coder/tests/dev_hooks.rs` decides each shape below through the real adapter.
#
# The protocol is one JSON object per line on stdin and stdout: the hello is answered with a hello,
# every guarded `tool.before` event with `deny`, and any other event with `continue`. A line is
# told by its first member (`{"type":"event"`, which the adapter always writes first), never by
# words anywhere in it: the model chooses the arguments of a call, and an argument that reads
# `"type":"shutdown"` must not stop this program. No jq: the
# protocol's lines are flat and small, and the image's shell and `printf` are enough (a flush per
# line, so the adapter's deadline is never spent in a buffer).
#
# The match is coarse on purpose, and it is a policy aid, not a sandbox: `git` and `push` anywhere
# in the command refuse it (`git log --grep push` too), so spacing, `git -C dir push`, `cd x && git
# push` and `GIT_TRACE=1 git push` are caught. A command that hides the words (`sh -c "g''it
# push"`, a script a repository ships, an alias) is not; what stops those is that the coder holds
# no credential a command can read (ADR 0065). Failing closed is the adapter's: no answer, or an
# answer that is not a verdict, refuses the call.

set -eu

# What the denied call's step records and the model reads. `cargo xtask dev e2e hooks` matches this line:
# keep it one line and its words.
reason="dev stack: the deployment's hook program denies a push (no git push here)"

# Whether the event line is a `tool.before` of a call that pushes. Only the payload is read: the
# line's own members carry the program's name, which has `git` and `push` in it. The payload is the
# last member of the line, and its own members (`tool`, `arguments`) may come in either order.
guarded() {
  case $1 in
    *'"point":"tool.before"'*) ;;
    *) return 1 ;;
  esac
  payload=${1#*'"payload":'}
  case $payload in
    *'"tool":"commit_and_push"'* | *'"tool":"publish_scratch"'*) return 0 ;;
    *'"tool":"run_command"'* | *'"tool":"run"'*)
      case $payload in
        *git*push* | *git*send-pack*) return 0 ;;
      esac
      ;;
  esac
  return 1
}

while IFS= read -r line; do
  case $line in
    '{"type":"hello"'*)
      printf '%s\n' '{"type":"hello","protocol":"adam-hooks/1","name":"no-git-push","version":1}'
      ;;
    '{"type":"shutdown"'*)
      exit 0
      ;;
    '{"type":"event"'*)
      case $line in
        *'"id":"'*) ;;
        *)
          # Not a line this program can answer: the adapter reads no reply and refuses the call,
          # which is the fail-closed answer it would give anyway.
          continue
          ;;
      esac
      id=${line#*'"id":"'}
      id=${id%%'"'*}
      if guarded "$line"; then
        printf '{"type":"reply","id":"%s","verdict":"deny","reason":"%s"}\n' "$id" "$reason"
      else
        printf '{"type":"reply","id":"%s","verdict":"continue"}\n' "$id"
      fi
      ;;
  esac
done
