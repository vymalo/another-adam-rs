#!/bin/sh
# git-http-backend for nginx (through fcgiwrap), plus one convenience: a request for a repository
# of an owner in AUTO_CREATE_OWNERS creates it first, empty, on branch main, with pushes
# enabled. That is what the GitHub mock's "create a repository" needs: it answers with a clone
# URL here, and the repository must exist when the coder first looks at it (as one that GitHub
# has just created exists, with no branch). Any other missing repository is a 404, as before.
#
# nginx sets GIT_PROJECT_ROOT and PATH_INFO=/<owner>/<repo>.git/<rest> (the owner and the
# repository name are `[A-Za-z0-9._-]+`: nginx.conf matched them).
set -eu

root=${GIT_PROJECT_ROOT:-/srv/git}
path=${PATH_INFO#/}
owner=${path%%/*}
repo=${path#*/}
repo=${repo%%/*}

# The git data API (nginx sets GIT_API_ROUTE for `/repos/<owner>/<repo>/git/...`): it answers here
# and exits, and never reaches git-http-backend. It lives in this file, not a script of its own,
# because the set of shell scripts only shrinks (tools/xtask/shell.allow).
# The git data API of GitHub, for the part the coder uses to publish a signed commit
# (`Worktree::push_signed`, crates/adam-code-host-github): blobs, trees, commits and refs, over
# the bare repositories of this server. mock-github (WireMock) proxies `/repos/<owner>/<repo>/git/...`
# here (dev/wiremock/mock-github/mappings/git-data.json), so a commit "made on GitHub" is a real
# commit that the next `git fetch` finds. Like GitHub, it takes no author and no committer from the
# request: the commit is by a made-up bot. NO AUTHENTICATION (see Dockerfile).
#
# nginx sets PATH_INFO=/<owner>/<repo>.git, GIT_API_ROUTE (what follows `git/`), REQUEST_METHOD and
# CONTENT_LENGTH. Routes (the JSON GitHub answers, cut to the fields the coder reads):
#   GET   git/commits/<sha>        {sha, tree: {sha}}
#   POST  git/blobs                {content, encoding}                                   -> {sha}
#   POST  git/trees                {base_tree, tree: [{path, mode, content|sha|null}]}   -> {sha}
#   POST  git/commits              {message, tree, parents}                              -> {sha}
#   POST  git/refs                 {ref, sha}                  422 if it exists          -> {ref}
#   PATCH git/refs/heads/<branch>  {sha, force}                404 if absent, 422 if not a fast-forward
if [ -n "${GIT_API_ROUTE:-}" ]; then
  gitdir="$root/$owner/$repo"
  route=${GIT_API_ROUTE:-}
  method=${REQUEST_METHOD:-GET}

  reply() { # reply <status> <reason> <json>
    printf 'Status: %s %s\r\nContent-Type: application/json; charset=utf-8\r\n\r\n%s\n' "$1" "$2" "$3"
    exit 0
  }
  fail() { # fail <status> <reason> <message>
    reply "$1" "$2" "$(jq -nc --arg m "$3" '{message: $m}')"
  }

  [ -d "$gitdir" ] || fail 404 'Not Found' 'Not Found'

  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  export GIT_DIR="$gitdir"
  if [ -n "${CONTENT_LENGTH:-}" ] && [ "$CONTENT_LENGTH" != 0 ]; then
    head -c "$CONTENT_LENGTH" > "$work/body.json"
  else
    printf '{}' > "$work/body.json"
  fi
  body() { jq -r "$1" "$work/body.json"; }

  case "$method $route" in
    "GET commits/"*)
      sha=${route#commits/}
      case "$sha" in *[!0-9a-f]* | "") fail 422 'Unprocessable Entity' 'Invalid sha' ;; esac
      tree=$(git rev-parse --verify --quiet "$sha^{tree}" 2>/dev/null) || fail 404 'Not Found' 'Not Found'
      reply 200 OK "$(jq -nc --arg s "$sha" --arg t "$tree" '{sha: $s, tree: {sha: $t}}')"
      ;;
    "POST blobs")
      if [ "$(body '.encoding // "utf-8"')" = base64 ]; then
        body '.content' | base64 -d | git hash-object -w --stdin > "$work/sha"
      else
        jq -j '.content' "$work/body.json" | git hash-object -w --stdin > "$work/sha"
      fi
      reply 201 Created "$(jq -nc --arg s "$(cat "$work/sha")" '{sha: $s}')"
      ;;
    "POST trees")
      # `update-index` wants a work tree; this one stays empty, the index is all that is used.
      mkdir "$work/tree"
      export GIT_INDEX_FILE="$work/index" GIT_WORK_TREE="$work/tree"
      base=$(body '.base_tree // empty')
      if [ -n "$base" ]; then
        git read-tree "$base" 2>/dev/null || fail 404 'Not Found' 'Not Found'
      else
        git read-tree --empty
      fi
      count=$(body '.tree | length')
      i=0
      while [ "$i" -lt "$count" ]; do
        entry=".tree[$i]"
        p=$(body "$entry.path")
        m=$(body "$entry.mode // \"100644\"")
        if [ "$(body "$entry | has(\"sha\") and .sha == null")" = true ]; then
          git update-index --force-remove -- "$p"
        elif [ "$(body "$entry | has(\"content\")")" = true ]; then
          jq -j "$entry.content" "$work/body.json" | git hash-object -w --stdin > "$work/sha"
          git update-index --add --cacheinfo "$m,$(cat "$work/sha"),$p"
        else
          git update-index --add --cacheinfo "$m,$(body "$entry.sha"),$p"
        fi
        i=$((i + 1))
      done
      tree=$(git write-tree)
      reply 201 Created "$(jq -nc --arg s "$tree" '{sha: $s}')"
      ;;
    "POST commits")
      tree=$(body '.tree')
      git cat-file -e "$tree^{tree}" 2>/dev/null || fail 422 'Unprocessable Entity' 'Tree SHA does not exist'
      body '.message' > "$work/message"
      set --
      for parent in $(body '.parents[]?'); do
        git cat-file -e "$parent^{commit}" 2>/dev/null || fail 422 'Unprocessable Entity' "Parent SHA $parent does not exist"
        set -- "$@" -p "$parent"
      done
      sha=$(GIT_AUTHOR_NAME='mock-github[bot]' GIT_AUTHOR_EMAIL='mock-github[bot]@users.noreply.github.invalid' \
        GIT_COMMITTER_NAME='mock-github[bot]' GIT_COMMITTER_EMAIL='mock-github[bot]@users.noreply.github.invalid' \
        git commit-tree "$tree" "$@" -F "$work/message")
      reply 201 Created "$(jq -nc --arg s "$sha" '{sha: $s}')"
      ;;
    "POST refs")
      ref=$(body '.ref')
      sha=$(body '.sha')
      case "$ref" in refs/heads/?*) ;; *) fail 422 'Unprocessable Entity' 'Reference name is invalid' ;; esac
      git cat-file -e "$sha^{commit}" 2>/dev/null || fail 422 'Unprocessable Entity' 'Object does not exist'
      if git rev-parse --verify --quiet "$ref" > /dev/null; then
        fail 422 'Unprocessable Entity' 'Reference already exists'
      fi
      git update-ref "$ref" "$sha"
      reply 201 Created "$(jq -nc --arg r "$ref" --arg s "$sha" '{ref: $r, object: {sha: $s, type: "commit"}}')"
      ;;
    "PATCH refs/heads/"*)
      ref="refs/heads/${route#refs/heads/}"
      sha=$(body '.sha')
      old=$(git rev-parse --verify --quiet "$ref") || fail 404 'Not Found' 'Not Found'
      git cat-file -e "$sha^{commit}" 2>/dev/null || fail 422 'Unprocessable Entity' 'Object does not exist'
      if [ "$(body '.force // false')" != true ] && ! git merge-base --is-ancestor "$old" "$sha"; then
        fail 422 'Unprocessable Entity' 'Update is not a fast forward'
      fi
      git update-ref "$ref" "$sha" "$old"
      reply 200 OK "$(jq -nc --arg r "$ref" --arg s "$sha" '{ref: $r, object: {sha: $s, type: "commit"}}')"
      ;;
    *) fail 404 'Not Found' 'Not Found' ;;
  esac
fi

allowed=$(cat /tmp/auto-create-owners 2>/dev/null || true)
for candidate in $allowed; do
  if [ "$candidate" = "$owner" ] && [ ! -d "$root/$owner/$repo" ]; then
    case "$repo" in
      *.git)
        mkdir -p "$root/$owner"
        # `git init` is safe to run twice at once: both end up with the same repository.
        git init -q --bare -b main --template= "$root/$owner/$repo"
        git --git-dir="$root/$owner/$repo" config http.receivepack true
        git --git-dir="$root/$owner/$repo" config http.uploadpack true
        ;;
    esac
  fi
done

exec /usr/libexec/git-core/git-http-backend
