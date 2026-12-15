{{/*
Value checks that must stop a render, not surface as a broken rollout. Included
from service.yaml, which every render contains, so they always run.
*/}}
{{- define "coder.validate" -}}
{{- if not (has .Values.topology (list "combined" "split")) -}}
{{- fail (printf "topology must be combined or split, got %q" (toString .Values.topology)) -}}
{{- end -}}
{{- if and (eq .Values.topology "split") .Values.config.role -}}
{{- fail "config.role is for topology=combined; topology=split sets ROLE itself (control-plane on the front, worker on the StatefulSet)" -}}
{{- end -}}
{{- /* database.backup: opt-in barman-cloud backups of the chart's own Cluster. The flag is checked always, the rest when it is on. */ -}}
{{- $bk := .Values.database.backup -}}
{{- if not (kindIs "bool" $bk.enabled) -}}
{{- fail (printf "database.backup.enabled must be true or false, got %q of type %s" (toString $bk.enabled) (kindOf $bk.enabled)) -}}
{{- end -}}
{{- if $bk.enabled -}}
{{- if not .Values.database.enabled -}}
{{- fail "database.backup.enabled needs database.enabled=true: the backups are of the Cluster this chart renders; back up an existing database where it is made" -}}
{{- end -}}
{{- if not (kindIs "bool" $bk.schedule.immediate) -}}
{{- fail (printf "database.backup.schedule.immediate must be true or false, got %q of type %s" (toString $bk.schedule.immediate) (kindOf $bk.schedule.immediate)) -}}
{{- end -}}
{{- $bucket := toString $bk.s3.bucket -}}
{{- if not (regexMatch "^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$" $bucket) -}}
{{- fail (printf "database.backup.s3.bucket must be a bucket name (3 to 63 of a-z, 0-9, - and ., a letter or a digit at both ends), got %q" $bucket) -}}
{{- end -}}
{{- if and (contains "." $bucket) (not $bk.s3.endpoint) -}}
{{- fail (printf "database.backup.s3.bucket %q has a dot: without an endpoint the bucket is AWS S3's, whose virtual-hosted names do not take one; rename it, or set database.backup.s3.endpoint" $bucket) -}}
{{- end -}}
{{- if and $bk.s3.endpoint (or (not (regexMatch "^https?://[^/@?#]+(/[^@?#]*)?$" (toString $bk.s3.endpoint))) (regexMatch "[\\s\"']" (toString $bk.s3.endpoint))) -}}
{{- fail "database.backup.s3.endpoint must be an http(s) URL with a host and no credentials, query, fragment, white space or quote, or empty (AWS S3)" -}}
{{- end -}}
{{- if $bk.s3.prefix -}}
{{- if or (not (regexMatch "^[A-Za-z0-9._/-]{1,128}$" (toString $bk.s3.prefix))) (contains ".." (toString $bk.s3.prefix)) -}}
{{- fail "database.backup.s3.prefix is at most 128 of A-Z, a-z, 0-9, ., _, - and /, with no .. and no segment that is only a dot" -}}
{{- end -}}
{{- range $seg := splitList "/" (toString $bk.s3.prefix) -}}
{{- if eq $seg "." -}}
{{- fail "database.backup.s3.prefix is at most 128 of A-Z, a-z, 0-9, ., _, - and /, with no .. and no segment that is only a dot" -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if not (regexMatch "^[a-z0-9-]+$" (toString $bk.s3.region)) -}}
{{- fail "database.backup.s3.region is required, a region name (eu-central-1; us-east-1 for a server that has none): the sidecar needs one to sign" -}}
{{- end -}}
{{- if not (regexMatch "^[a-z0-9]([-a-z0-9.]{0,251}[a-z0-9])?$" (toString $bk.credentialsSecret.name)) -}}
{{- fail "database.backup.credentialsSecret.name is required: the name of an existing Secret with the S3 access key id and secret access key (the chart never holds them)" -}}
{{- end -}}
{{- range $k := list $bk.credentialsSecret.accessKeyIdKey $bk.credentialsSecret.secretAccessKeyKey -}}
{{- if not (regexMatch "^[-._a-zA-Z0-9]{1,253}$" (toString $k)) -}}
{{- fail (printf "database.backup.credentialsSecret keys must be Secret key names (letters, digits, -, _ and .), got %q" (toString $k)) -}}
{{- end -}}
{{- end -}}
{{- if and (not (kindIs "invalid" $bk.serverName)) (not (kindIs "string" $bk.serverName)) -}}
{{- fail (printf "database.backup.serverName must be a string (empty: the Cluster's own name), got %s" (kindOf $bk.serverName)) -}}
{{- end -}}
{{- if and $bk.serverName (not (regexMatch "^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$" (toString $bk.serverName))) -}}
{{- fail (printf "database.backup.serverName must be at most 63 lower-case letters, digits and -, a letter or a digit at both ends (empty: the Cluster's own name), got %q" (toString $bk.serverName)) -}}
{{- end -}}
{{- if not (regexMatch "^[1-9][0-9]{0,2}[dwm]$" (toString $bk.retention)) -}}
{{- fail (printf "database.backup.retention must be a whole number and the unit d, w or m, such as 30d or 4w, got %q" (toString $bk.retention)) -}}
{{- end -}}
{{- /* CloudNativePG's schedule has SIX fields, seconds first; a Unix crontab line of five is not one. */ -}}
{{- $fields := regexSplit "\\s+" (trim (toString $bk.schedule.cron)) -1 -}}
{{- if ne (len $fields) 6 -}}
{{- fail (printf "database.backup.schedule.cron must have six fields, seconds first (\"0 17 3 * * *\" is 03:17:00 every day), got %d in %q" (len $fields) (toString $bk.schedule.cron)) -}}
{{- end -}}
{{- range $f := $fields -}}
{{- if not (regexMatch "^[0-9A-Za-z*/,?-]+$" $f) -}}
{{- fail (printf "database.backup.schedule.cron: %q is not a cron field (digits, letters, * / , - ? only)" $f) -}}
{{- end -}}
{{- end -}}
{{- if not (has (toString $bk.wal.compression) (list "bzip2" "gzip" "lz4" "snappy" "xz" "zstd")) -}}
{{- fail (printf "database.backup.wal.compression must be one of bzip2, gzip, lz4, snappy, xz, zstd, got %q" (toString $bk.wal.compression)) -}}
{{- end -}}
{{- if not (has (toString $bk.data.compression) (list "bzip2" "gzip" "snappy")) -}}
{{- fail (printf "database.backup.data.compression must be one of bzip2, gzip, snappy, got %q" (toString $bk.data.compression)) -}}
{{- end -}}
{{- end -}}
{{- $dbSecret := default "" .Values.database.existingSecret.name | toString | trim -}}
{{- if and .Values.database.enabled $dbSecret -}}
{{- fail "database.enabled=true and database.existingSecret.name are both set: the chart creates its own Cluster, or it reads an existing database's Secret, not both" -}}
{{- end -}}
{{- if and (not .Values.database.enabled) (not $dbSecret) -}}
{{- fail "database.enabled=false needs database.existingSecret.name (a Secret in the release namespace whose key, `uri` by default, holds the Postgres connection string): every pod needs DATABASE_URL" -}}
{{- end -}}
{{- /* The Cluster's PostgreSQL: 18 or later (adam ADR 0082, decision 11; the store refuses an older server at startup, exit 78). A tag whose major is below 18 is refused here, at render time. */ -}}
{{- /* The database's pool and direct URL (adam ADR 0092): the bounds the process enforces at startup, refused here first. */ -}}
{{- $dbPool := default dict .Values.database.pool -}}
{{- $dbDirect := default dict .Values.database.directUrlSecret -}}
{{- if and (not $dbDirect.name) (ne (default "uri" $dbDirect.key) "uri") -}}
{{- fail "database.directUrlSecret.key is set but database.directUrlSecret.name is empty: name the Secret that holds the database's own URL" -}}
{{- end -}}
{{- if and $dbDirect.name (eq (toString $dbDirect.name) (toString $dbSecret)) (eq (default "uri" $dbDirect.key) (default "uri" .Values.database.existingSecret.key)) -}}
{{- fail "database.directUrlSecret is the same Secret key as database.existingSecret: the direct URL must differ from DATABASE_URL (leave directUrlSecret empty to use DATABASE_URL)" -}}
{{- end -}}
{{- range $key, $bounds := dict "pool.maxConnections" (list $dbPool.maxConnections 2 65535) "pool.minConnections" (list $dbPool.minConnections 0 65535) "pool.acquireTimeoutMs" (list $dbPool.acquireTimeoutMs 1 2592000000) "pool.idleTimeoutMs" (list $dbPool.idleTimeoutMs 0 2592000000) "pool.maxLifetimeMs" (list $dbPool.maxLifetimeMs 0 2592000000) "statementTimeoutMs" (list .Values.database.statementTimeoutMs 0 86400000) -}}
{{- $v := index $bounds 0 -}}
{{- if not (kindIs "invalid" $v) -}}
{{- if or (not (or (kindIs "float64" $v) (kindIs "int" $v) (kindIs "int64" $v))) (lt ($v | float64) (index $bounds 1 | float64)) (gt ($v | float64) (index $bounds 2 | float64)) (ne ($v | float64) (floor ($v | float64))) -}}
{{- fail (printf "database.%s must be a whole number from %v to %v (or null for the default), got %v" $key (index $bounds 1) (index $bounds 2) $v) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if and (not (kindIs "invalid" $dbPool.minConnections)) (gt ($dbPool.minConnections | float64) (default 16 $dbPool.maxConnections | float64)) -}}
{{- fail "database.pool.minConnections must not exceed database.pool.maxConnections (16 when unset)" -}}
{{- end -}}
{{- if .Values.database.enabled -}}
{{- $dbImage := default "" .Values.database.imageName | toString | trim -}}
{{- if not $dbImage -}}
{{- fail "database.imageName is empty: the Cluster's PostgreSQL image, 18 or later, by tag and digest (the operator's own default is its release's, 17 up to CloudNativePG 1.27)" -}}
{{- end -}}
{{- if regexMatch ":([0-9]|1[0-7])([.@-]|$)" $dbImage -}}
{{- fail (printf "database.imageName %s is older than PostgreSQL 18, the coder's floor (adam ADR 0082): the store refuses it at startup" $dbImage) -}}
{{- end -}}
{{- end -}}
{{- /* The coder's memory (adam ADR 0081, decision 12: fail closed): a bad value is refused here, as the binary would refuse it at startup. */ -}}
{{- if and .Values.config.siMemory (not (has (toString .Values.config.siMemory) (list "on" "off"))) -}}
{{- fail (printf "config.siMemory must be on or off (or empty to leave SI_MEMORY unset), got %q" (toString .Values.config.siMemory)) -}}
{{- end -}}
{{- if and .Values.config.siMemoryDir (not (hasPrefix "/" (toString .Values.config.siMemoryDir))) -}}
{{- fail "config.siMemoryDir must be an absolute path (it is mounted there and given to the binary as SI_MEMORY_DIR)" -}}
{{- end -}}
{{- if and .Values.config.siMemoryClaim (not .Values.config.siMemoryDir) -}}
{{- fail "config.siMemoryClaim is set but config.siMemoryDir is empty: name the folder the claim is mounted at" -}}
{{- end -}}
{{- /* An agent is a single main process: a memory folder is locked by the process that opens it, so one claim cannot be mounted by several replicas (each would stop at startup, exit 78). Without a claim each pod has its own emptyDir. */ -}}
{{- if and (gt (int .Values.replicaCount) 1) .Values.config.siMemoryClaim (include "coder.siMemoryDir" .) -}}
{{- fail "config.siMemoryClaim with replicaCount > 1 would mount one memory folder in several pods: an agent is a single main process and the second pod stops at startup (exit 78). Leave config.siMemoryClaim empty (an emptyDir per pod), or keep replicaCount at 1 (see deploy/coder/README.md, One main process per memory folder)" -}}
{{- end -}}
{{- $memUrl := default dict (default dict .Values.config.memory).urlSecret -}}
{{- if or (and $memUrl.name (not $memUrl.key)) (and $memUrl.key (not $memUrl.name)) -}}
{{- fail "config.memory.urlSecret needs both name and key (the Secret and the key that hold MEMORY_URL), or neither" -}}
{{- end -}}
{{- /* The promotion pass (adam ADR 0096 decision 7): a bad value is refused here, as the binary would refuse it at startup (exit 78). */ -}}
{{- $mp := default dict .Values.config.memoryPromotion -}}
{{- $mpToken := default dict $mp.tokenSecret -}}
{{- if and $mp.mode (not (has (toString $mp.mode) (list "off" "builtin" "a2a"))) -}}
{{- fail (printf "config.memoryPromotion.mode must be off, builtin or a2a (or empty to leave MEMORY_PROMOTION unset), got %q" (toString $mp.mode)) -}}
{{- end -}}
{{- if has (toString $mp.mode) (list "builtin" "a2a") -}}
{{- if not $memUrl.name -}}
{{- fail (printf "config.memoryPromotion.mode %s needs an L2: set config.memory.urlSecret (or leave the mode empty)" $mp.mode) -}}
{{- end -}}
{{- if not .Values.config.siMemoryDir -}}
{{- fail (printf "config.memoryPromotion.mode %s needs an L1 folder: set config.siMemoryDir (or leave the mode empty)" $mp.mode) -}}
{{- end -}}
{{- end -}}
{{- if or (and $mpToken.name (not $mpToken.key)) (and $mpToken.key (not $mpToken.name)) -}}
{{- fail "config.memoryPromotion.tokenSecret needs both name and key (the Secret and the key that hold MEMORY_PROMOTION_TOKEN), or neither" -}}
{{- end -}}
{{- if eq (toString $mp.mode) "a2a" -}}
{{- if not $mp.url -}}
{{- fail "config.memoryPromotion.mode a2a needs config.memoryPromotion.url, the delegate's A2A endpoint" -}}
{{- end -}}
{{- if not (regexMatch "^(https://|http://(localhost|127\\.0\\.0\\.1|\\[::1\\])([:/]|$))" (toString $mp.url)) -}}
{{- fail "config.memoryPromotion.url must be an https URL, or http on a loopback host (localhost, 127.0.0.1, [::1])" -}}
{{- end -}}
{{- if not $mpToken.name -}}
{{- fail "config.memoryPromotion.mode a2a needs config.memoryPromotion.tokenSecret: no token means no delegation" -}}
{{- end -}}
{{- else if eq (toString $mp.mode) "builtin" -}}
{{- if or $mp.url $mpToken.name -}}
{{- fail "config.memoryPromotion.url and .tokenSecret are for mode a2a only: the binary refuses them beside builtin" -}}
{{- end -}}
{{- end -}}
{{- $placement := include "coder.placement" . -}}
{{- if eq $placement "a2a-only" -}}
{{- fail "workspace.placement a2a-only is refused for the coder: every tool of the coder needs a workspace (a2a-only is for hosts whose agents only call remote agents). Use shared, affinity or isolated" -}}
{{- end -}}
{{- if not (has $placement (list "" "shared" "affinity" "isolated")) -}}
{{- fail (printf "workspace.placement must be one of shared, affinity or isolated (or empty for the single-worker default), got %q" $placement) -}}
{{- end -}}
{{- if not (has (include "coder.maxAccessTier" .) (list "" "plan" "edits" "auto" "bypass")) -}}
{{- fail (printf "accessTiers.max must be plan, edits, auto or bypass (or empty for auto), got %q" (include "coder.maxAccessTier" .)) -}}
{{- end -}}
{{- if and (include "coder.maxAccessTier" .) (hasKey .Values.config.extraEnv "MAX_ACCESS_TIER") -}}
{{- fail "accessTiers.max is set and config.extraEnv sets MAX_ACCESS_TIER: set one (extraEnv would override the cap the chart renders)" -}}
{{- end -}}
{{- $uploads := include "coder.uploadsInlineMaxBytes" . -}}
{{- if and $uploads (not (and (regexMatch "^[0-9]{1,10}$" $uploads) (ge (int64 $uploads) 1) (le (int64 $uploads) 268435456))) -}}
{{- fail (printf "uploads.inlineMaxBytes must be a whole number of bytes from 1 to 268435456 (256 MiB), or empty for the default, got %q" $uploads) -}}
{{- end -}}
{{- if and $uploads (hasKey .Values.config.extraEnv "UPLOADS_INLINE_MAX_BYTES") -}}
{{- fail "uploads.inlineMaxBytes is set and config.extraEnv sets UPLOADS_INLINE_MAX_BYTES: set one (extraEnv would override the limit the chart renders)" -}}
{{- end -}}
{{- if not (has (toString .Values.github.auth) (list "token" "app")) -}}
{{- fail (printf "github.auth must be token or app, got %q" (toString .Values.github.auth)) -}}
{{- end -}}
{{- if include "coder.githubApp" . -}}
{{- if not (include "coder.githubAppId" .) -}}
{{- fail "github.auth=app needs github.app.id (the App's application ID or client ID)" -}}
{{- end -}}
{{- $pinned := include "coder.githubAppPinned" . -}}
{{- $owners := include "coder.githubAppOwners" . -}}
{{- if and $pinned $owners -}}
{{- fail "github.app.installationId and github.app.owners are both set: pin one installation, or list the accounts the App may act for (an installation is found for each), not both" -}}
{{- end -}}
{{- if not (or $pinned $owners) -}}
{{- fail "github.auth=app needs github.app.installationId (one installation, a positive integer) or github.app.owners (the accounts the App may act for: the installation of each is found)" -}}
{{- end -}}
{{- if and $pinned (le (int64 (include "coder.githubAppInstallationId" .)) 0) -}}
{{- fail "github.app.installationId must be a positive integer" -}}
{{- end -}}
{{- if not .Values.github.app.privateKeySecret -}}
{{- fail "github.auth=app needs github.app.privateKeySecret: the name of a Secret with the App's private key under the key private-key.pem" -}}
{{- end -}}
{{- end -}}
{{- /* The optional A2A features (values `a2a.*`). */ -}}
{{- if not (kindIs "slice" .Values.a2a.push.allowedUrls) -}}
{{- fail (printf "a2a.push.allowedUrls must be a list of URL prefixes or hosts, got %q" (toString .Values.a2a.push.allowedUrls)) -}}
{{- end -}}
{{- range .Values.a2a.push.allowedUrls -}}
{{- if or (not (kindIs "string" .)) (not (regexMatch "^[^,[:space:]]+$" .)) -}}
{{- fail (printf "a2a.push.allowedUrls entries must be non-empty text with no comma or space (a URL prefix such as https://hooks.example.com/a2a/, or a host such as hooks.example.com), got %q" (toString .)) -}}
{{- end -}}
{{- if and (hasPrefix "http://" .) (not $.Values.a2a.push.allowPrivateAddresses) -}}
{{- fail (printf "a2a.push.allowedUrls entry %q is plain http, which push notifications accept only for a loopback webhook with a2a.push.allowPrivateAddresses (development): use https" .) -}}
{{- end -}}
{{- end -}}
{{- if not (kindIs "bool" .Values.a2a.push.allowPrivateAddresses) -}}
{{- fail (printf "a2a.push.allowPrivateAddresses must be true or false, got %q" (toString .Values.a2a.push.allowPrivateAddresses)) -}}
{{- end -}}
{{- if and .Values.a2a.push.allowPrivateAddresses (not .Values.a2a.push.allowedUrls) -}}
{{- fail "a2a.push.allowPrivateAddresses has no effect without a2a.push.allowedUrls (push notifications are off while the allow-list is empty)" -}}
{{- end -}}
{{- range $path, $limit := dict "a2a.push.giveUpAfterSecs" (list .Values.a2a.push.giveUpAfterSecs 604800) "a2a.push.requestTimeoutSecs" (list .Values.a2a.push.requestTimeoutSecs 120) -}}
{{- $value := int64 (index $limit 0) -}}
{{- if or (lt $value 1) (gt $value (int64 (index $limit 1))) -}}
{{- fail (printf "%s must be a whole number of seconds from 1 to %d, got %q" $path (int64 (index $limit 1)) (toString (index $limit 0))) -}}
{{- end -}}
{{- end -}}
{{- if and (not .Values.a2a.cardSigning.secretName) (or .Values.a2a.cardSigning.keyId .Values.a2a.cardSigning.jku) -}}
{{- fail "a2a.cardSigning.keyId and a2a.cardSigning.jku need a2a.cardSigning.secretName: the signature is off without a key" -}}
{{- end -}}
{{- if and .Values.a2a.cardSigning.secretName (not (regexMatch "^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$" (toString .Values.a2a.cardSigning.secretName))) -}}
{{- fail (printf "a2a.cardSigning.secretName must be the name of a Secret, got %q" (toString .Values.a2a.cardSigning.secretName)) -}}
{{- end -}}
{{- range $path, $name := dict "A2A_PUSH_ALLOWED_URLS" (include "coder.a2aPush" .) "A2A_CARD_SIGNING_KEY_FILE" (include "coder.a2aCardSigning" .) -}}
{{- if and $name (hasKey $.Values.config.extraEnv $path) -}}
{{- fail (printf "config.extraEnv.%s is set while the a2a.* value that sets it is on: the chart sets it itself" $path) -}}
{{- end -}}
{{- end -}}
{{- /* GET /internal/activity on a port of its own (values `activity`, adam ADR 0083). */ -}}
{{- if not (kindIs "bool" .Values.activity.enabled) -}}
{{- fail (printf "activity.enabled must be true or false, got %q" (toString .Values.activity.enabled)) -}}
{{- end -}}
{{- range $name := list "ACTIVITY_LISTEN_ADDR" "ACTIVITY_BEARER_TOKENS" -}}
{{- if hasKey $.Values.config.extraEnv $name -}}
{{- fail (printf "config.extraEnv.%s is set: the activity listener is set by activity.* only, and its tokens come from a Secret (activity.tokensSecret), never from a value" $name) -}}
{{- end -}}
{{- end -}}
{{- if .Values.activity.enabled -}}
{{- $activityPort := int64 .Values.activity.port -}}
{{- if or (lt $activityPort 1) (gt $activityPort 65535) -}}
{{- fail (printf "activity.port must be a port number (1 to 65535), got %q" (toString .Values.activity.port)) -}}
{{- end -}}
{{- if eq $activityPort 8080 -}}
{{- fail "activity.port is 8080, the A2A port: the activity route needs a port of its own" -}}
{{- end -}}
{{- if and .Values.githubMcp.enabled (eq $activityPort (int64 .Values.githubMcp.port)) -}}
{{- fail (printf "activity.port is githubMcp.port (%d): the GitHub MCP sidecar listens there, pick another port" $activityPort) -}}
{{- end -}}
{{- $activitySecret := default "" .Values.activity.tokensSecret.name | toString | trim -}}
{{- if not $activitySecret -}}
{{- fail "activity.enabled needs activity.tokensSecret.name: the Secret (in the release namespace) whose key holds the activity listener's tokens. The chart never takes a token as a value, and the process refuses to start without one (fail closed)" -}}
{{- end -}}
{{- if not (regexMatch "^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$" $activitySecret) -}}
{{- fail (printf "activity.tokensSecret.name must be the name of a Secret, got %q" $activitySecret) -}}
{{- end -}}
{{- if not (regexMatch "^[-._a-zA-Z0-9]+$" (default "" .Values.activity.tokensSecret.key | toString)) -}}
{{- fail (printf "activity.tokensSecret.key must be a key of a Secret (letters, digits, -, _ and .), got %q" (toString .Values.activity.tokensSecret.key)) -}}
{{- end -}}
{{- if .Values.networkPolicy.enabled -}}
{{- $activityNs := default "" .Values.activity.allowedNamespace | toString | trim -}}
{{- if not $activityNs -}}
{{- fail "activity.enabled with networkPolicy.enabled needs activity.allowedNamespace: the namespace whose pods may reach the activity port (and only that port)" -}}
{{- end -}}
{{- if not (regexMatch "^[a-z0-9]([-a-z0-9]*[a-z0-9])?$" $activityNs) -}}
{{- fail (printf "activity.allowedNamespace must be the name of a namespace, got %q" $activityNs) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if .Values.githubMcp.enabled -}}
{{- $port := int64 .Values.githubMcp.port -}}
{{- if or (lt $port 1) (gt $port 65535) -}}
{{- fail (printf "githubMcp.port must be a port number (1 to 65535), got %q" (toString .Values.githubMcp.port)) -}}
{{- end -}}
{{- end -}}
{{- /* The extra MCP servers (values `mcp.*`): a file the binary merges over the agent's own mcp.json. */ -}}
{{- range $path, $value := dict "mcp.context7.enabled" .Values.mcp.context7.enabled "mcp.websearch.allowInsecure" .Values.mcp.websearch.allowInsecure -}}
{{- if not (has (toString $value) (list "true" "false")) -}}
{{- fail (printf "%s must be true or false, got %q" $path (toString $value)) -}}
{{- end -}}
{{- end -}}
{{- if or (include "coder.mcpWebsearch" .) (include "coder.mcpContext7" .) -}}
{{- if hasKey .Values.config.extraEnv "ADAM_EXTRA_MCP_FILE" -}}
{{- fail "config.extraEnv.ADAM_EXTRA_MCP_FILE is set while mcp.websearch.url or mcp.context7.enabled is on: the chart then sets it itself, to the file it mounts" -}}
{{- end -}}
{{- range $id, $on := dict "websearch" (include "coder.mcpWebsearch" .) "context7" (include "coder.mcpContext7" .) -}}
{{- if $on -}}
{{- $s := get $.Values.mcp $id -}}
{{- $url := trim (toString $s.url) -}}
{{- if not (regexMatch "^https?://[^/@?#[:space:]$]+([/?][^[:space:]$]*)?$" $url) -}}
{{- fail (printf "mcp.%s.url must be an http or https URL with no user name, password or ${VAR} in it (a secret in a URL reaches the logs), got %q" $id $url) -}}
{{- end -}}
{{- if not (regexMatch "^[!#$%&'*+.^_`|~0-9A-Za-z-]+$" (toString $s.header)) -}}
{{- fail (printf "mcp.%s.header must be an HTTP header name, got %q" $id (toString $s.header)) -}}
{{- end -}}
{{- if contains "${" (toString $s.valuePrefix) -}}
{{- fail (printf "mcp.%s.valuePrefix must be plain text such as \"Bearer \": the token is added by the chart, from the Secret" $id) -}}
{{- end -}}
{{- if not (kindIs "slice" $s.tools) -}}
{{- fail (printf "mcp.%s.tools must be a list of tool names (for example [web_search]), got %q" $id (toString $s.tools)) -}}
{{- end -}}
{{- if not (kindIs "bool" $s.optional) -}}
{{- fail (printf "mcp.%s.optional must be true or false, got %q" $id (toString $s.optional)) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if and (include "coder.mcpPlainHttp" .) (hasKey .Values.config.extraEnv "MCP_ALLOW_INSECURE") (not (include "coder.extraEnvInsecure" .)) -}}
{{- fail (printf "config.extraEnv.MCP_ALLOW_INSECURE is %q while an extra MCP server is at a plain http:// URL on another machine: the coder would refuse that server at startup. Set it to \"true\" (knowing that it covers every MCP server and the thread-tools endpoints), remove it, or use an https URL" (toString (get .Values.config.extraEnv "MCP_ALLOW_INSECURE"))) -}}
{{- end -}}
{{- if and (include "coder.mcpPlainHttp" .) (not (eq (toString .Values.mcp.websearch.allowInsecure) "true")) (not (include "coder.extraEnvInsecure" .)) -}}
{{- fail "an extra MCP server is at a plain http:// URL on another machine, which the coder refuses unless MCP_ALLOW_INSECURE is set: set mcp.websearch.allowInsecure=true (or config.extraEnv.MCP_ALLOW_INSECURE=\"true\") knowing that it covers every MCP server of the agent and the thread-tools endpoints senders announce, and that the bearer crosses the network in the clear; or use an https URL" -}}
{{- end -}}
{{- if include "coder.runsWorkers" . -}}
{{- if not .Values.externalSecrets.enabled -}}
{{- fail "mcp.websearch.url or mcp.context7.enabled is on, and their keys come from the ExternalSecret only: set externalSecrets.enabled=true (a key is never a chart value)" -}}
{{- end -}}
{{- if and (include "coder.mcpWebsearch" .) (not .Values.externalSecrets.properties.searchMcpToken) -}}
{{- fail "mcp.websearch.url is set: externalSecrets.properties.searchMcpToken must name the AWS property of its bearer token" -}}
{{- end -}}
{{- if and (include "coder.mcpContext7" .) (not .Values.externalSecrets.properties.context7ApiKey) -}}
{{- fail "mcp.context7.enabled is true: externalSecrets.properties.context7ApiKey must name the AWS property of its API key" -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* The per-model profiles (values `config.modelProfiles`, ADR 0063 and ADR 0064): one JSON file, a map. */ -}}
{{- if and .Values.config.modelProfiles (not (kindIs "map" .Values.config.modelProfiles)) -}}
{{- fail (printf "config.modelProfiles must be a map of model ids to profiles (the file is JSON), got %q" (toString .Values.config.modelProfiles)) -}}
{{- end -}}
{{- if kindIs "map" .Values.config.modelProfiles -}}
{{- range $key := list "profiles" "presets" -}}
{{- if hasKey $.Values.config.modelProfiles $key -}}
{{- if not (kindIs "map" (get $.Values.config.modelProfiles $key)) -}}
{{- fail (printf "config.modelProfiles.%s must be a map, got %q" $key (toString (get $.Values.config.modelProfiles $key))) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if and (include "coder.modelProfiles" .) (hasKey .Values.config.extraEnv "MODEL_ALIASES_FILE") -}}
{{- fail "config.modelProfiles is set and config.extraEnv sets MODEL_ALIASES_FILE: the chart sets it itself, to the file it mounts" -}}
{{- end -}}
{{- /* config.modelWire: responses, chat or anthropic. */ -}}
{{- if and .Values.config.modelWire (not (has (toString .Values.config.modelWire) (list "responses" "chat" "anthropic"))) -}}
{{- fail (printf "config.modelWire must be empty, responses, chat or anthropic, got %q" (toString .Values.config.modelWire)) -}}
{{- end -}}
{{- if and .Values.config.modelWire (hasKey .Values.config.extraEnv "MODEL_WIRE") -}}
{{- fail "config.modelWire is set and config.extraEnv sets MODEL_WIRE: set one" -}}
{{- end -}}
{{- /* config.modelAnthropicAuth and config.modelAnthropicVersion: settings of the anthropic wire only (MODEL_ANTHROPIC_*). */ -}}
{{- if and .Values.config.modelAnthropicAuth (not (has (toString .Values.config.modelAnthropicAuth) (list "x-api-key" "bearer"))) -}}
{{- fail (printf "config.modelAnthropicAuth must be empty, x-api-key or bearer, got %q" (toString .Values.config.modelAnthropicAuth)) -}}
{{- end -}}
{{- if and (or .Values.config.modelAnthropicAuth .Values.config.modelAnthropicVersion) (ne (toString .Values.config.modelWire) "anthropic") -}}
{{- fail "config.modelAnthropicAuth and config.modelAnthropicVersion only fit config.modelWire: anthropic" -}}
{{- end -}}
{{- range $name := list "MODEL_ANTHROPIC_AUTH" "MODEL_ANTHROPIC_VERSION" -}}
{{- if hasKey $.Values.config.extraEnv $name -}}
{{- fail (printf "config.extraEnv sets %s: use config.modelAnthropicAuth or config.modelAnthropicVersion" $name) -}}
{{- end -}}
{{- end -}}
{{- /* config.modelExtraBody: a JSON object (a map, or a string that parses to one); config.modelEchoReasoning: a member name. */ -}}
{{- with include "coder.modelExtraBody" . -}}
{{- $parsed := fromJson . -}}
{{- if or (hasKey $parsed "Error") (not (kindIs "map" $parsed)) -}}
{{- fail "config.modelExtraBody must be a JSON object (a map, or a string like {\"reasoning_effort\":\"medium\"})" -}}
{{- end -}}
{{- if hasKey $.Values.config.extraEnv "MODEL_EXTRA_BODY" -}}
{{- fail "config.modelExtraBody is set and config.extraEnv sets MODEL_EXTRA_BODY: set one" -}}
{{- end -}}
{{- range $key := list "model" "messages" "tools" "tool_choice" "stream" -}}
{{- if hasKey $parsed $key -}}
{{- fail (printf "config.modelExtraBody may not set %q: the runtime owns it" $key) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if and .Values.config.modelEchoReasoning (not (has (toString .Values.config.modelEchoReasoning) (list "reasoning_content" "reasoning"))) -}}
{{- fail (printf "config.modelEchoReasoning must be empty, reasoning_content or reasoning, got %q" (toString .Values.config.modelEchoReasoning)) -}}
{{- end -}}
{{- if and .Values.config.modelEchoReasoning (hasKey .Values.config.extraEnv "MODEL_ECHO_REASONING") -}}
{{- fail "config.modelEchoReasoning is set and config.extraEnv sets MODEL_ECHO_REASONING: set one" -}}
{{- end -}}
{{- /* config.modelContextWindow: a whole number of tokens from 1 to 2^53 - 1, which the binary would otherwise refuse with exit 78. */ -}}
{{- with include "coder.modelContextWindow" . -}}
{{- if or (not (regexMatch "^[1-9][0-9]{0,15}$" .)) (gt (int64 .) 9007199254740991) -}}
{{- fail (printf "config.modelContextWindow must be a whole number of tokens from 1 to 9007199254740991, like 1000000, got %q" .) -}}
{{- end -}}
{{- /* The variable it renders, or its deprecated alias, in extraEnv too: two answers to one question (ADR 0088). */ -}}
{{- range list "DEFAULT_MODEL_CONTEXT_WINDOW" "MODEL_CONTEXT_WINDOW" -}}
{{- if hasKey $.Values.config.extraEnv . -}}
{{- fail (printf "config.modelContextWindow is set and config.extraEnv sets %s: set one" .) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* The urgency settings (ADR 0098): what the binary would refuse with exit 78, refused at render time. */ -}}
{{- $words := dict "modelUrgencyCeiling" (list "interactive" "deferred" "bulk") "modelUrgencyFallback" (list "nearest" "fail") "modelUrgencyDeferredOrder" (list "tier-first" "off-peak-first") "modelUrgencyRetention" (list "allow" "forbid") "modelBackgroundWindow" (list "off" "soonest" "2h" "8h") "modelServiceTier" (list "flex" "spot") "modelProvider" (list "deepinfra" "openrouter" "together") -}}
{{- $set := dict -}}
{{- range $line := splitList "\n" (include "coder.urgencyKeys" .) -}}
{{- $p := splitList " " $line -}}
{{- $key := index $p 0 -}}
{{- $var := index $p 1 -}}
{{- with include "coder.urgencyText" (get $.Values.config $key) -}}
{{- $txt := . -}}
{{- $_ := set $set $key $txt -}}
{{- if hasKey $.Values.config.extraEnv $var -}}
{{- fail (printf "config.%s is set and config.extraEnv sets %s: set one" $key $var) -}}
{{- end -}}
{{- if hasKey $words $key -}}
{{- if not (has $txt (get $words $key)) -}}
{{- fail (printf "config.%s must be empty or one of %s (%s), got %q" $key (join ", " (get $words $key)) $var $txt) -}}
{{- end -}}
{{- else if eq $key "modelBatch" -}}
{{- if not (has $txt (list "true" "false")) -}}
{{- fail (printf "config.modelBatch must be true or false (MODEL_BATCH), got %q" $txt) -}}
{{- end -}}
{{- else if eq $key "modelTierBudgetRetries" -}}
{{- if not (regexMatch "^([0-9]|10)$" $txt) -}}
{{- fail (printf "config.modelTierBudgetRetries must be a whole number from 0 to 10 (MODEL_TIER_BUDGET_RETRIES), got %q" $txt) -}}
{{- end -}}
{{- else if or (eq $key "modelTierBudgetBackoff") (eq $key "modelTierBudgetMaxWait") -}}
{{- /* A time: whole seconds, or a number with ms, s or m. Backoff 1ms to 5m, max wait 1ms to 10m. */ -}}
{{- if not (regexMatch "^[0-9]{1,9}(ms|s|m)?$" $txt) -}}
{{- fail (printf "config.%s must be a time such as 500ms, 2s or 1m (%s), got %q" $key $var $txt) -}}
{{- end -}}
{{- $n := int64 (regexFind "^[0-9]+" $txt) -}}
{{- $ms := mul $n 1000 -}}
{{- if hasSuffix "ms" $txt -}}{{- $ms = $n -}}{{- else if hasSuffix "m" $txt -}}{{- $ms = mul $n 60000 -}}{{- end -}}
{{- $max := ternary 300000 600000 (eq $key "modelTierBudgetBackoff") -}}
{{- if or (lt $ms 1) (gt $ms $max) -}}
{{- fail (printf "config.%s must be from 1ms to %s (%s), got %q" $key (ternary "5m" "10m" (eq $key "modelTierBudgetBackoff")) $var $txt) -}}
{{- end -}}
{{- else if eq $key "modelJobMaxWait" -}}
{{- /* Whole seconds, or a number with s, m, h or d: 60s to 30d. */ -}}
{{- if not (regexMatch "^[0-9]{1,9}(s|m|h|d)?$" $txt) -}}
{{- fail (printf "config.modelJobMaxWait must be whole seconds or a number with s, m, h or d, like 6h (MODEL_JOB_MAX_WAIT), got %q" $txt) -}}
{{- end -}}
{{- $n := int64 (regexFind "^[0-9]+" $txt) -}}
{{- $secs := $n -}}
{{- if hasSuffix "m" $txt -}}{{- $secs = mul $n 60 -}}{{- else if hasSuffix "h" $txt -}}{{- $secs = mul $n 3600 -}}{{- else if hasSuffix "d" $txt -}}{{- $secs = mul $n 86400 -}}{{- end -}}
{{- if or (lt $secs 60) (gt $secs 2592000) -}}
{{- fail (printf "config.modelJobMaxWait must be from 60s to 30d (MODEL_JOB_MAX_WAIT), got %q" $txt) -}}
{{- end -}}
{{- else if eq $key "modelPeakHours" -}}
{{- /* `<days> <hh:mm-hh:mm>[,<hh:mm-hh:mm>] UTC`, rules joined by `;`. */ -}}
{{- $day := "(Mon|Tue|Wed|Thu|Fri|Sat|Sun)" -}}
{{- $win := "([01][0-9]|2[0-3]):[0-5][0-9]-([01][0-9]|2[0-3]):[0-5][0-9]" -}}
{{- $rule := printf "^(\\*|%s(-%s)?) %s(,%s)* UTC$" $day $day $win $win -}}
{{- range $r := splitList ";" $txt -}}
{{- if not (regexMatch $rule (trim $r)) -}}
{{- fail (printf "config.modelPeakHours must be like 'Mon-Fri 01:00-04:00,06:00-10:00 UTC' (rules joined by ;, UTC only), got %q" $txt) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* What needs what: each is exit 78 in the binary. The other setting may come from config.extraEnv. */ -}}
{{- $wire := default (default "responses" (get .Values.config.extraEnv "MODEL_WIRE" | toString)) (.Values.config.modelWire | toString | trim | lower) -}}
{{- $tier := or (hasKey $set "modelServiceTier") (hasKey .Values.config.extraEnv "MODEL_SERVICE_TIER") -}}
{{- range $k := list "modelTierBudgetRetries" "modelTierBudgetBackoff" "modelTierBudgetMaxWait" -}}
{{- if and (hasKey $set $k) (not $tier) -}}
{{- fail (printf "config.%s needs config.modelServiceTier: a tier budget without a tier is exit 78" $k) -}}
{{- end -}}
{{- end -}}
{{- if and (hasKey $set "modelServiceTier") (ne $wire "chat") -}}
{{- fail (printf "config.modelServiceTier needs the chat wire (config.modelWire: chat), the wire is %s" $wire) -}}
{{- end -}}
{{- if and (hasKey $set "modelBackgroundWindow") (ne (get $set "modelBackgroundWindow") "off") (ne $wire "responses") -}}
{{- fail (printf "config.modelBackgroundWindow needs the responses wire, the wire is %s" $wire) -}}
{{- end -}}
{{- if and (hasKey $set "modelJobMaxWait") (not (eq (get $set "modelBatch") "true")) (not (and (hasKey $set "modelBackgroundWindow") (ne (get $set "modelBackgroundWindow") "off"))) (not (hasKey .Values.config.extraEnv "MODEL_BATCH")) (not (hasKey .Values.config.extraEnv "MODEL_BACKGROUND_WINDOW")) -}}
{{- fail "config.modelJobMaxWait needs config.modelBatch or config.modelBackgroundWindow (exit 78 without one)" -}}
{{- end -}}
{{- /* config.maxParallelToolCalls: a whole number from 1 to 32, which the binary would otherwise refuse with exit 78. */ -}}
{{- with include "coder.maxParallelToolCalls" . -}}
{{- if or (not (regexMatch "^[1-9][0-9]?$" .)) (gt (int64 .) 32) -}}
{{- fail (printf "config.maxParallelToolCalls must be a whole number from 1 to 32 (the tool calls of a model turn that run at once), got %q" .) -}}
{{- end -}}
{{- if hasKey $.Values.config.extraEnv "MAX_PARALLEL_TOOL_CALLS" -}}
{{- fail "config.maxParallelToolCalls is set and config.extraEnv sets MAX_PARALLEL_TOOL_CALLS: set one" -}}
{{- end -}}
{{- end -}}
{{- /* config.maxProcesses (1 to 256) and config.maxGitProcesses (1 to 64): whole numbers, which the binary would otherwise refuse with exit 78. */ -}}
{{- with include "coder.settingText" .Values.config.maxProcesses -}}
{{- if or (not (regexMatch "^[1-9][0-9]{0,2}$" .)) (gt (int64 .) 256) -}}
{{- fail (printf "config.maxProcesses must be a whole number from 1 to 256 (the processes of a worker at once), got %q" .) -}}
{{- end -}}
{{- end -}}
{{- with include "coder.settingText" .Values.config.maxGitProcesses -}}
{{- if or (not (regexMatch "^[1-9][0-9]?$" .)) (gt (int64 .) 64) -}}
{{- fail (printf "config.maxGitProcesses must be a whole number from 1 to 64 (the git processes of a worker at once), got %q" .) -}}
{{- end -}}
{{- end -}}
{{- /* A setting and the same variable in config.extraEnv: set one. */ -}}
{{- range $key, $name := dict "maxProcesses" "MAX_PROCESSES" "maxGitProcesses" "MAX_GIT_PROCESSES" "commandMemoryMax" "COMMAND_MEMORY_MAX" "commandCpuMax" "COMMAND_CPU_MAX" -}}
{{- if and (include "coder.settingText" (index $.Values.config $key)) (hasKey $.Values.config.extraEnv $name) -}}
{{- fail (printf "config.%s is set and config.extraEnv sets %s: set one" $key $name) -}}
{{- end -}}
{{- end -}}
{{- /* The enumerated settings: the binary refuses anything else with exit 78. */ -}}
{{- range $key, $spec := dict "modelPromptCacheKey" (list "MODEL_PROMPT_CACHE_KEY" "off" "conversation") "modelInputModalities" (list "MODEL_INPUT_MODALITIES" "text" "text,image") "languageServers" (list "LANGUAGE_SERVERS" "on" "off") -}}
{{- $value := toString (default "" (get $.Values.config $key)) -}}
{{- if and $value (not (has $value (rest $spec))) -}}
{{- fail (printf "config.%s must be one of %s or empty, got %q" $key (join ", " (rest $spec)) $value) -}}
{{- end -}}
{{- if and $value (hasKey $.Values.config.extraEnv (first $spec)) -}}
{{- fail (printf "config.%s is set and config.extraEnv sets %s: set one" $key (first $spec)) -}}
{{- end -}}
{{- end -}}
{{- /* config.sessions: whole numbers inside the binary's bounds. */ -}}
{{- range $key, $spec := dict "maxOpen" (list "SESSION_MAX_OPEN" 1 100) "maxWorking" (list "SESSION_MAX_WORKING" 1 32) "maxRounds" (list "SESSION_MAX_ROUNDS" 2 200) "idleDays" (list "SESSION_IDLE_DAYS" 1 365) -}}
{{- with include "coder.settingText" (get $.Values.config.sessions $key) -}}
{{- if or (not (regexMatch "^[1-9][0-9]{0,2}$" .)) (lt (int64 .) (int64 (index $spec 1))) (gt (int64 .) (int64 (index $spec 2))) -}}
{{- fail (printf "config.sessions.%s must be a whole number from %d to %d, got %q" $key (int64 (index $spec 1)) (int64 (index $spec 2)) .) -}}
{{- end -}}
{{- if hasKey $.Values.config.extraEnv (first $spec) -}}
{{- fail (printf "config.sessions.%s is set and config.extraEnv sets %s: set one" $key (first $spec)) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- with include "coder.settingText" .Values.config.sessions.maxWorking -}}
{{- with include "coder.settingText" $.Values.config.sessions.maxOpen -}}
{{- if gt (int64 (include "coder.settingText" $.Values.config.sessions.maxWorking)) (int64 .) -}}
{{- fail "config.sessions.maxWorking must be at most config.sessions.maxOpen" -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* config.references: a list of repositories with a name, a url and a description. */ -}}
{{- if and .Values.config.references (not (kindIs "slice" .Values.config.references)) -}}
{{- fail "config.references must be a list of {name, url, description, branch?}" -}}
{{- end -}}
{{- range $i, $r := .Values.config.references -}}
{{- if or (not (kindIs "map" $r)) (not $r.name) (not $r.url) (not $r.description) -}}
{{- fail (printf "config.references[%d] must be a map with name, url and description" $i) -}}
{{- end -}}
{{- end -}}
{{- if and .Values.config.references (hasKey .Values.config.extraEnv "ADAM_REFERENCES_FILE") -}}
{{- fail "config.references is set and config.extraEnv sets ADAM_REFERENCES_FILE: the chart sets it itself, to the file it mounts" -}}
{{- end -}}
{{- /* config.hooks: the deployment's hook programs (ADR 0050, slice P3). */ -}}
{{- $hooks := default dict .Values.config.hooks -}}
{{- if not (kindIs "bool" (default false $hooks.allowPrograms)) -}}
{{- fail (printf "config.hooks.allowPrograms must be true or false, got %q" (toString $hooks.allowPrograms)) -}}
{{- end -}}
{{- if and $hooks.configMap (not $hooks.allowPrograms) -}}
{{- fail "config.hooks.configMap is set and config.hooks.allowPrograms is false: a file that names a program is refused without the switch (exit 78), so set both or neither" -}}
{{- end -}}
{{- if and $hooks.allowPrograms (not $hooks.configMap) -}}
{{- fail "config.hooks.allowPrograms is true and config.hooks.configMap is empty: there is no hooks file to run programs from" -}}
{{- end -}}
{{- if and $hooks.configMap (or (not $hooks.file) (contains "/" (toString $hooks.file)) (hasPrefix "." (toString $hooks.file))) -}}
{{- fail "config.hooks.file must be a key of the ConfigMap: a plain name with no slash that does not start with a dot" -}}
{{- end -}}
{{- if and $hooks.configMap (or (hasKey .Values.config.extraEnv "ADAM_HOOKS_FILE") (hasKey .Values.config.extraEnv "HOOKS_ALLOW_PROGRAMS")) -}}
{{- fail "config.hooks.configMap is set and config.extraEnv sets ADAM_HOOKS_FILE or HOOKS_ALLOW_PROGRAMS: the chart sets both itself" -}}
{{- end -}}
{{- /* config.modelBaseUrlFromSecret: MODEL_BASE_URL from the ExternalSecret, not from config.modelBaseUrl. */ -}}
{{- if not (kindIs "bool" .Values.config.modelBaseUrlFromSecret) -}}
{{- fail (printf "config.modelBaseUrlFromSecret must be true or false, got %q" (toString .Values.config.modelBaseUrlFromSecret)) -}}
{{- end -}}
{{- if include "coder.modelBaseUrlFromSecret" . -}}
{{- if include "coder.modelBaseUrlLiteral" . -}}
{{- fail "config.modelBaseUrlFromSecret is on and config.modelBaseUrl is set: the gateway's URL comes from the ExternalSecret then, so a URL in values would be written in git and ignored. Remove config.modelBaseUrl (the default placeholder, or empty, counts as unset), or turn the option off" -}}
{{- end -}}
{{- if hasKey .Values.config.extraEnv "MODEL_BASE_URL" -}}
{{- fail "config.modelBaseUrlFromSecret is on and config.extraEnv sets MODEL_BASE_URL: the chart sets it itself, from the ExternalSecret. Remove it from config.extraEnv" -}}
{{- end -}}
{{- if not .Values.externalSecrets.enabled -}}
{{- fail "config.modelBaseUrlFromSecret is on and its value comes from the ExternalSecret only: set externalSecrets.enabled=true, or turn the option off and set config.modelBaseUrl" -}}
{{- end -}}
{{- if not .Values.externalSecrets.properties.modelBaseUrl -}}
{{- fail "config.modelBaseUrlFromSecret is on: externalSecrets.properties.modelBaseUrl must name the AWS property that holds the gateway's URL (model_base_url)" -}}
{{- end -}}
{{- end -}}
{{- /* Model-call signing is gone (adam ADR 0104): a value that asked for it is refused, never ignored, so a deployment that believes its calls are signed hears it. */ -}}
{{- if hasKey .Values "turnSigning" -}}
{{- fail "turnSigning was removed: adam signs no model call (the person's envelope and its binding travel with each call). Remove the value" -}}
{{- end -}}
{{- range $name := list "turnSigningKey" "turnVerifyKeys" -}}
{{- if hasKey $.Values.externalSecrets.properties $name -}}
{{- fail (printf "externalSecrets.properties.%s was removed: adam signs no model call. Remove the value" $name) -}}
{{- end -}}
{{- end -}}
{{- if hasKey .Values.image "signedRepository" -}}
{{- fail "image.signedRepository was removed: there is one coder image and it signs no model call. Remove the value" -}}
{{- end -}}
{{- range $name, $_ := (.Values.config.extraEnv | default dict) -}}
{{- if or (hasPrefix "RUN_CERT_" $name) (hasPrefix "TURN_SIGNING_" $name) (hasPrefix "TURN_VERIFY_" $name) -}}
{{- fail (printf "config.extraEnv.%s was removed with model-call signing (adam ADR 0104): the coder exits 78 on it. Remove it" $name) -}}
{{- end -}}
{{- end -}}
{{- /* config.modelAuth: MODEL_AUTH, a string, one of key, device or injector (the binary folds case but not whitespace; the chart normalises before rendering). */ -}}
{{- if not (kindIs "string" .Values.config.modelAuth) -}}
{{- fail (printf "config.modelAuth must be a string: key, device, injector or leaf, or empty for the binary's default (leaf with leaf.enabled, else key); got %q" (toString .Values.config.modelAuth)) -}}
{{- end -}}
{{- $modelAuth := include "coder.modelAuth" . -}}
{{- if not (has $modelAuth (list "" "key" "device" "injector" "leaf")) -}}
{{- fail (printf "config.modelAuth must be key, device, injector or leaf (or empty for the binary's default, leaf with leaf.enabled, else key), got %q" $modelAuth) -}}
{{- end -}}
{{- /* mcp.caConfigMap: the private CA of the MCP servers and the thread-tools endpoint, a ConfigMap key mounted for MCP_CA_FILE. */ -}}
{{- if .Values.mcp.caConfigMap.name -}}
{{- if not (regexMatch "^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$" (toString .Values.mcp.caConfigMap.name)) -}}
{{- fail (printf "mcp.caConfigMap.name must be the name of a ConfigMap, got %q" (toString .Values.mcp.caConfigMap.name)) -}}
{{- end -}}
{{- if not (regexMatch "^[-._a-zA-Z0-9]+$" (toString .Values.mcp.caConfigMap.key)) -}}
{{- fail (printf "mcp.caConfigMap.key must be a key of the ConfigMap (letters, digits, - _ .), got %q" (toString .Values.mcp.caConfigMap.key)) -}}
{{- end -}}
{{- if hasKey .Values.config.extraEnv "MCP_CA_FILE" -}}
{{- fail "mcp.caConfigMap is set and config.extraEnv sets MCP_CA_FILE: set only the ConfigMap (the chart renders the variable from it)" -}}
{{- end -}}
{{- end -}}
{{- /* leaf (adam ADR 0109): the process's own signing leaf. */ -}}
{{- if not (kindIs "bool" .Values.leaf.enabled) -}}
{{- fail (printf "leaf.enabled must be true or false, got %q" (toString .Values.leaf.enabled)) -}}
{{- end -}}
{{- if .Values.leaf.enabled -}}
{{- if not (kindIs "string" .Values.leaf.issuerUrl) -}}
{{- fail "leaf.issuerUrl must be a string: the issuer's in-cluster address" -}}
{{- end -}}
{{- if not (regexMatch "^https?://[^/\\s]+" (.Values.leaf.issuerUrl | trim)) -}}
{{- fail "leaf.issuerUrl is required with leaf.enabled: the issuer's in-cluster address, an absolute http or https URL (the chart names no default)" -}}
{{- end -}}
{{- if or (not (kindIs "string" .Values.leaf.audience)) (not (trim .Values.leaf.audience)) -}}
{{- fail "leaf.audience must be the issuer's name, a non-empty string (the audience of the projected token)" -}}
{{- end -}}
{{- range $name := list "LEAF_SOURCE" "LEAF_ISSUER_URL" "LEAF_ISSUER_AUDIENCE" "LEAF_TOKEN_PATH" "LEAF_CHAIN_FILE" "LEAF_KEY_FILE" -}}
{{- if hasKey $.Values.config.extraEnv $name -}}
{{- fail (printf "leaf.enabled is set and config.extraEnv sets %s: set the leaf values (the chart renders the LEAF_* variables from them, and the key never goes in the environment)" $name) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* config.a2aBindings: the bindings the agent serves (adam ADR 0108, amended 2026-12-06): `signed` and `standard`, each at most once; `signed` and `verify.enabled` go together. */ -}}
{{- if hasKey .Values.config "a2aStandard" -}}
{{- fail "config.a2aStandard is gone (the owner, 2026-12-06): set config.a2aBindings to a list of `signed` and `standard`, any, both or none" -}}
{{- end -}}
{{- if not (kindIs "slice" .Values.config.a2aBindings) -}}
{{- fail (printf "config.a2aBindings must be a list of `signed` and `standard`, got %q" (toString .Values.config.a2aBindings)) -}}
{{- end -}}
{{- range $word := .Values.config.a2aBindings -}}
{{- if not (has $word (list "signed" "standard")) -}}
{{- fail (printf "config.a2aBindings names %q: the words are `signed` (the agent's own API on /rpc) and `standard` (the standard A2A bindings)" (toString $word)) -}}
{{- end -}}
{{- end -}}
{{- if ne (len .Values.config.a2aBindings) (len (uniq .Values.config.a2aBindings)) -}}
{{- fail "config.a2aBindings names a binding twice" -}}
{{- end -}}
{{- if and (has "signed" .Values.config.a2aBindings) (not .Values.verify.enabled) -}}
{{- fail "config.a2aBindings names `signed`, which needs verify.enabled: the signed API is checked against the identity provider's records" -}}
{{- end -}}
{{- if and .Values.verify.enabled (not (has "signed" .Values.config.a2aBindings)) -}}
{{- fail "verify.enabled needs `signed` in config.a2aBindings: the verify settings serve the signed API" -}}
{{- end -}}
{{- if not (kindIs "bool" .Values.config.a2aSchedules) -}}
{{- fail (printf "config.a2aSchedules must be true or false, got %q" (toString .Values.config.a2aSchedules)) -}}
{{- end -}}
{{- /* verify and identity (adam ADRs 0108 and 0110): the check of a call on /rpc and who the user is. */ -}}
{{- if not (kindIs "bool" .Values.verify.enabled) -}}
{{- fail (printf "verify.enabled must be true or false, got %q" (toString .Values.verify.enabled)) -}}
{{- end -}}
{{- if .Values.verify.enabled -}}
{{- if or (not .Values.verify.redisUrlSecret.name) (not .Values.verify.redisUrlSecret.key) -}}
{{- fail "verify.enabled needs verify.redisUrlSecret.name and .key: the Secret and the key that hold VERIFY_REDIS_URL (a URL is never a value)" -}}
{{- end -}}
{{- if or (not (kindIs "string" .Values.verify.idpKey)) (not (trim .Values.verify.idpKey)) -}}
{{- fail "verify.enabled needs verify.idpKey: the identity provider's Ed25519 public key that seals the records (base64url)" -}}
{{- end -}}
{{- if not (has .Values.identity.mode (list "" "stamp" "envelope")) -}}
{{- fail (printf "identity.mode must be stamp or envelope (or empty for the binary's default, stamp), got %q" (toString .Values.identity.mode)) -}}
{{- end -}}
{{- if and (eq .Values.identity.mode "envelope") (not .Values.identity.promptAudience) -}}
{{- fail "identity.mode=envelope needs identity.promptAudience: the origin the person's device signed for" -}}
{{- end -}}
{{- range $name := list "VERIFY_REDIS_URL" "VERIFY_IDP_KEY" "VERIFY_REDIS_CLUSTER" "VERIFY_REDIS_CA_FILE" "VERIFY_RECORDS_PREFIX" "VERIFY_REPLAY_PREFIX" "IDENTITY_MODE" "IDENTITY_PROMPT_AUDIENCE" "IDENTITY_AGENT_NAMES" -}}
{{- if hasKey $.Values.config.extraEnv $name -}}
{{- fail (printf "verify.enabled is set and config.extraEnv sets %s: set the verify and identity values (the chart renders these variables from them)" $name) -}}
{{- end -}}
{{- end -}}
{{- else -}}
{{- if or .Values.identity.mode .Values.identity.promptAudience .Values.identity.agentNames .Values.verify.idpKey .Values.verify.caFile .Values.verify.recordsPrefix .Values.verify.replayPrefix .Values.verify.cluster -}}
{{- fail "verify.enabled is off and a verify or identity value is set: turn verify.enabled on, or unset them (the agent serves no /rpc without it)" -}}
{{- end -}}
{{- end -}}
{{- if and (eq $modelAuth "leaf") (not .Values.leaf.enabled) -}}
{{- fail "config.modelAuth=leaf needs leaf.enabled=true: the process signs with a leaf it gets from the issuer (the coder exits 78 without a leaf source)" -}}
{{- end -}}
{{- if and $modelAuth (hasKey .Values.config.extraEnv "MODEL_AUTH") -}}
{{- fail "config.modelAuth is set and config.extraEnv sets MODEL_AUTH: set one (the chart renders MODEL_AUTH from the value)" -}}
{{- end -}}
{{- if include "coder.runsWorkers" . -}}
{{- if eq $modelAuth "device" -}}
{{- range $name := list "MODEL_OAUTH_ISSUER" "MODEL_OAUTH_CLIENT_ID" -}}
{{- if not (trim (toString (default "" (get $.Values.config.extraEnv $name)))) -}}
{{- fail (printf "config.modelAuth=device needs config.extraEnv.%s: the coder signs in with the device grant and refuses to start without it (exit 78)" $name) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if eq $modelAuth "injector" -}}
{{- range $name := list "MODEL_OAUTH_ISSUER" "MODEL_OAUTH_CLIENT_ID" "MODEL_OAUTH_SCOPE" -}}
{{- if hasKey $.Values.config.extraEnv $name -}}
{{- fail (printf "config.modelAuth=injector takes no sign-in: remove config.extraEnv.%s (the coder refuses a non-empty MODEL_OAUTH_* under the injector, exit 78)" $name) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* runPods (ADR 0019): a pod of its own for each active run. */ -}}
{{- if not (kindIs "bool" .Values.runPods.enabled) -}}
{{- fail (printf "runPods.enabled must be true or false, got %q" (toString .Values.runPods.enabled)) -}}
{{- end -}}
{{- /* A command that runs next to the GitHub App's key file can read it (ADR 0036, decision 6): refused, as the coder refuses it, unless accepted. */ -}}
{{- if not (kindIs "bool" .Values.runPods.allowCommandsNextToSecrets) -}}
{{- fail (printf "runPods.allowCommandsNextToSecrets must be true or false, got %q" (toString .Values.runPods.allowCommandsNextToSecrets)) -}}
{{- end -}}
{{- if hasKey .Values.config.extraEnv "ALLOW_COMMANDS_NEXT_TO_SECRETS" -}}
{{- fail "config.extraEnv sets ALLOW_COMMANDS_NEXT_TO_SECRETS: set runPods.allowCommandsNextToSecrets instead (the chart renders the variable from it, and only then)" -}}
{{- end -}}
{{- if and (include "coder.commandsReadTheAppKey" .) (not (include "coder.allowCommandsNextToSecrets" .)) -}}
{{- fail "github.auth=app with runPods.enabled=false runs the commands of a run (run_command, run, run_checks) in the coder's own container, next to the App's private key file: a command can read the key, mint installation tokens and act as the App at any access tier, a `plan` included, and the coder refuses to start that way (exit 78), so a rollout would crash-loop. Set runPods.enabled=true (the commands then run in pods that have no key; needs Kubernetes 1.37 or later, the chart's floor), or set runPods.allowCommandsNextToSecrets=true to accept the risk (see deploy/coder/README.md, \"The access tiers\", and docs/how-to/deploy-the-coder.md, \"Upgrading an App deployment\")" -}}
{{- end -}}
{{- if include "coder.runPods" . -}}
{{- $rp := .Values.runPods -}}
{{- if and (gt (int .Values.replicaCount) 1) (not (include "coder.sharedWork" .)) -}}
{{- fail "runPods.enabled with replicaCount > 1 needs workspace.placement shared or affinity (a ReadWriteMany volume): a run pod mounts one claim, and the per-pod ReadWriteOnce claim of a coder pod cannot serve the runs of the others" -}}
{{- end -}}
{{- if not (kindIs "bool" $rp.admissionPolicy.enabled) -}}
{{- fail (printf "runPods.admissionPolicy.enabled must be true or false, got %q" (toString $rp.admissionPolicy.enabled)) -}}
{{- end -}}
{{- if and (not $rp.admissionPolicy.enabled) (not (eq (toString $rp.admissionPolicy.disableAcknowledged) "true")) -}}
{{- fail "runPods.admissionPolicy.enabled=false leaves the coder able to make any pod in its namespace (mount the host, read any Secret, run privileged): the admission policy is the guard that makes the RBAC safe. Keep it, or set runPods.admissionPolicy.disableAcknowledged=true to say you know" -}}
{{- end -}}
{{- if and $rp.admissionPolicy.enabled (semverCompare "<1.37.0-0" .Capabilities.KubeVersion.Version) -}}
{{- fail (printf "runPods needs Kubernetes 1.37 or later (the chart's floor, ADR 0080) for its ValidatingAdmissionPolicy (admissionregistration.k8s.io/v1), and this cluster is %s" .Capabilities.KubeVersion.Version) -}}
{{- end -}}
{{- if not (and $rp.image.repository $rp.image.tag) -}}
{{- fail "runPods.image.repository and runPods.image.tag are required (and runPods.image.digest, which the chart ships: an image is pinned by tag and digest)" -}}
{{- end -}}
{{- if and $rp.image.digest (not (regexMatch "^sha256:[0-9a-f]{64}$" (toString $rp.image.digest))) -}}
{{- fail (printf "runPods.image.digest must be sha256:<64 hex digits>, got %q" (toString $rp.image.digest)) -}}
{{- end -}}
{{- if not (regexMatch "^[a-z0-9]([-a-z0-9]*[a-z0-9])?$" (toString $rp.container)) -}}
{{- fail (printf "runPods.container must be a container name (lowercase letters, digits and -), got %q" (toString $rp.container)) -}}
{{- end -}}
{{- /* ADR 0052: the image prefixes a repository's devcontainer.json may name (use_repository_environment). */ -}}
{{- $repositoryPrefixes := default (list) (default dict $rp.repositoryImages).allowedPrefixes -}}
{{- if not (kindIs "slice" $repositoryPrefixes) -}}
{{- fail (printf "runPods.repositoryImages.allowedPrefixes must be a list of image prefixes, got %q" (toString $repositoryPrefixes)) -}}
{{- end -}}
{{- range $prefix := $repositoryPrefixes -}}
{{- if or (not (kindIs "string" $prefix)) (not (regexMatch "^[A-Za-z0-9][A-Za-z0-9._/:@-]*[/:]$" (trim (toString $prefix)))) -}}
{{- fail (printf "runPods.repositoryImages.allowedPrefixes entry %q is not an image prefix: end it with `/` (a registry path such as ghcr.io/acme/) or `:` (a tag such as ghcr.io/acme/tool:), and name no `*` or ${...} variable; a bare host or repository name would admit a look-alike (ghcr.io would admit ghcr.io.evil.com)" (toString $prefix)) -}}
{{- end -}}
{{- end -}}
{{- if and (include "coder.runPodRepositoryImages" .) (hasKey .Values.config.extraEnv "RUN_POD_REPOSITORY_IMAGES") -}}
{{- fail "config.extraEnv sets RUN_POD_REPOSITORY_IMAGES while runPods.repositoryImages.allowedPrefixes is set: the chart renders it from the value, into the coder and the admission policy" -}}
{{- end -}}
{{- /* ADR 0052, slice 7b and 7c: the workspace image is `<name>@sha256:<64 lower-case hex digits>`, the shape the coder checks at startup. */ -}}
{{- $workspaceImage := default "" $rp.workspaceImage -}}
{{- if not (kindIs "string" $workspaceImage) -}}
{{- fail (printf "runPods.workspaceImage must be a string, got %q" (toString $workspaceImage)) -}}
{{- end -}}
{{- with include "coder.runPodWorkspaceImage" . -}}
{{- $name := regexReplaceAll "@sha256:[0-9a-f]{64}$" . "" -}}
{{- if or (eq $name .) (not (regexMatch "^[A-Za-z0-9][A-Za-z0-9._/:-]*$" $name)) (hasSuffix "/" $name) (hasSuffix ":" $name) (contains "//" $name) (contains ":" (last (splitList "/" $name))) -}}
{{- fail (printf "runPods.workspaceImage %q is not an image pinned by digest: use <name>@sha256:<64 lower-case hex digits>, with no tag, no second @, no white space and no ${...} variable (a tag can move, a digest cannot)" .) -}}
{{- end -}}
{{- end -}}
{{- if and (include "coder.runPodWorkspaceImage" .) (hasKey .Values.config.extraEnv "RUN_POD_WORKSPACE_IMAGE") -}}
{{- fail "config.extraEnv sets RUN_POD_WORKSPACE_IMAGE while runPods.workspaceImage is set: the chart renders it from the value, into the coder and the admission policy" -}}
{{- end -}}
{{- if not (get (get $rp.resources "limits" | default dict) "memory") -}}
{{- fail "runPods.resources.limits.memory is required: the quota counts it, and a pod without a memory limit is refused by it" -}}
{{- end -}}
{{- /* The git sandbox container of the coder pod (ADR 0041, open decision 6): always rendered with run pods. */ -}}
{{- if not (kindIs "map" $rp.gitSandbox) -}}
{{- fail "runPods.gitSandbox must be a map (resources, tmpSize, maxCommands); the git sandbox container is always rendered with run pods" -}}
{{- end -}}
{{- if not (kindIs "map" $rp.gitSandbox.resources) -}}
{{- fail "runPods.gitSandbox.resources must be a map (requests and limits)" -}}
{{- end -}}
{{- if not (get (get $rp.gitSandbox.resources "limits" | default dict) "memory") -}}
{{- fail "runPods.gitSandbox.resources.limits.memory is required: a program that a repository's configuration makes git run in the sandbox must be stopped by the container's limit, not by the node's, and the sandbox's /tmp counts against it" -}}
{{- end -}}
{{- if not (regexMatch "^[0-9]+(\\.[0-9]+)?(Ki|Mi|Gi|Ti|k|M|G|T)?$" (toString $rp.gitSandbox.tmpSize)) -}}
{{- fail (printf "runPods.gitSandbox.tmpSize must be a quantity such as 64Mi, got %q" (toString $rp.gitSandbox.tmpSize)) -}}
{{- end -}}
{{- if or (not (regexMatch "^[0-9]+$" (toString $rp.gitSandbox.maxCommands))) (lt (int64 $rp.gitSandbox.maxCommands) 1) (gt (int64 $rp.gitSandbox.maxCommands) 4096) -}}
{{- fail (printf "runPods.gitSandbox.maxCommands must be a whole number from 1 to 4096 (GIT_SANDBOX_MAX_COMMANDS), got %q" (toString $rp.gitSandbox.maxCommands)) -}}
{{- end -}}
{{- if hasKey .Values.config.extraEnv "GIT_SANDBOX_SOCKET" -}}
{{- fail "config.extraEnv sets GIT_SANDBOX_SOCKET while runPods.enabled is on: the chart sets it itself, to the socket of the git sandbox container it runs in the coder pod" -}}
{{- end -}}
{{- if not (regexMatch "^[0-9]+(\\.[0-9]+)?(Ki|Mi|Gi|Ti|k|M|G|T)?$" (toString $rp.quota.limitsMemory)) -}}
{{- fail (printf "runPods.quota.limitsMemory must be a quantity such as 8Gi, got %q" (toString $rp.quota.limitsMemory)) -}}
{{- end -}}
{{- if lt (int64 $rp.quota.pods) 1 -}}
{{- fail (printf "runPods.quota.pods must be at least 1, got %q" (toString $rp.quota.pods)) -}}
{{- end -}}
{{- range $name, $v := dict "idleSecs" $rp.idleSecs "waitSecs" $rp.waitSecs "readyTimeoutSecs" $rp.readyTimeoutSecs "cargoBuildJobs" $rp.cargoBuildJobs -}}
{{- if not (regexMatch "^[0-9]+$" (toString $v)) -}}
{{- fail (printf "runPods.%s must be a whole number of at least 0, got %q" $name (toString $v)) -}}
{{- end -}}
{{- end -}}
{{- if lt (int64 $rp.readyTimeoutSecs) 1 -}}
{{- fail "runPods.readyTimeoutSecs must be at least 1" -}}
{{- end -}}
{{- /* The Rust constants the chart cannot see: an idle pod is deleted after idleSecs, the sweep looks every 60 s and the
       delete has a 2 s grace, so a run's wait must outlast all three or it gives up while a slot is about to free. */ -}}
{{- if and (gt (int64 $rp.idleSecs) 0) (lt (int64 $rp.waitSecs) (add (int64 $rp.idleSecs) 62)) -}}
{{- fail (printf "runPods.waitSecs (%d) must be at least runPods.idleSecs + 62 (%d): an idle pod's slot frees only after its idle life, the 60 s sweep and the 2 s delete grace, so a smaller wait gives up while a slot is about to free (set runPods.idleSecs=0 to keep the pod until the run ends)" (int64 $rp.waitSecs) (add (int64 $rp.idleSecs) 62)) -}}
{{- end -}}
{{- /* The CPU guard (draft): the bounds the coder checks again at start (exit 78), so that a sync fails and keeps the running pods. */ -}}
{{- with $rp.cpuGuard -}}
{{- if .enabled -}}
{{- if not (has (toString .action) (list "flag" "stop")) -}}
{{- fail (printf "runPods.cpuGuard.action must be flag or stop, got %q" (toString .action)) -}}
{{- end -}}
{{- if ne (toString .source) "metrics-api" -}}
{{- fail (printf "runPods.cpuGuard.source must be metrics-api, got %q" (toString .source)) -}}
{{- end -}}
{{- range $name, $b := dict "sampleSecs" (list 10 300) "quietSecs" (list 60 3600) "sustainedSecs" (list 120 7200) "warmupSecs" (list 0 900) -}}
{{- $v := toString (index $.Values.runPods.cpuGuard $name) -}}
{{- if or (not (regexMatch "^[0-9]+$" $v)) (lt (int64 $v) (int64 (index $b 0))) (gt (int64 $v) (int64 (index $b 1))) -}}
{{- fail (printf "runPods.cpuGuard.%s must be a whole number from %d to %d, got %q" $name (int64 (index $b 0)) (int64 (index $b 1)) $v) -}}
{{- end -}}
{{- end -}}
{{- $high := toString .highFraction -}}
{{- if or (not (regexMatch "^[0-9]+(\\.[0-9]+)?$" $high)) (lt (float64 $high) 0.5) (gt (float64 $high) 1.0) -}}
{{- fail (printf "runPods.cpuGuard.highFraction must be a number from 0.5 to 1.0, got %q" $high) -}}
{{- end -}}
{{- $warn := toString .warnSecs -}}
{{- if or (not (regexMatch "^[0-9]+$" $warn)) (and (ne $warn "0") (or (lt (int64 $warn) 600) (gt (int64 $warn) 86400))) -}}
{{- fail (printf "runPods.cpuGuard.warnSecs must be 0 (off) or a whole number from 600 to 86400, got %q" $warn) -}}
{{- end -}}
{{- if lt (int64 .sustainedSecs) (mul 2 (int64 .sampleSecs)) -}}
{{- fail "runPods.cpuGuard.sustainedSecs must be at least 2 x sampleSecs" -}}
{{- end -}}
{{- if and (eq (toString .action) "stop") (gt (int64 .quietSecs) (int64 .sustainedSecs)) -}}
{{- fail "runPods.cpuGuard.quietSecs must not be larger than sustainedSecs with the stop action" -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if not (kindIs "map" $rp.extraEnv) -}}
{{- fail "runPods.extraEnv must be a name -> value map" -}}
{{- end -}}
{{- if hasKey $rp.extraEnv "MODEL_API_KEY" -}}
{{- fail "runPods.extraEnv sets MODEL_API_KEY: a run pod holds no model key (ADR 0038), and a secret is never a chart value" -}}
{{- end -}}
{{- /* The run pods' network policy is deny by default (ADR 0042): its switch is gone, and turning it off would be open egress. */ -}}
{{- if and (hasKey $rp.networkPolicy "enabled") (not (eq (toString $rp.networkPolicy.enabled) "true")) -}}
{{- fail "runPods.networkPolicy.enabled is no longer a choice: run pods reach the internet only through the egress proxy, and the policy that makes it the one way out is always rendered (ADR 0042). Remove the value. To let a run pod reach an in-cluster target, add a rule to runPods.networkPolicy.extraEgress and its host to runPods.egressProxy.extraNoProxy; to let it reach a host on the internet, add the host to runPods.egressProxy.extraAllow" -}}
{{- end -}}
{{- range $name, $list := dict "blockedCIDRs" $rp.networkPolicy.blockedCIDRs "clusterCIDRs" $rp.networkPolicy.clusterCIDRs -}}
{{- if not (kindIs "slice" $list) -}}
{{- fail (printf "runPods.networkPolicy.%s must be a list of IPv4 CIDRs such as 10.0.0.0/8, got %q" $name (toString $list)) -}}
{{- end -}}
{{- range $list -}}
{{- if not (regexMatch "^[0-9]{1,3}(\\.[0-9]{1,3}){3}/[0-9]{1,2}$" (toString .)) -}}
{{- fail (printf "runPods.networkPolicy.blockedCIDRs and clusterCIDRs take IPv4 CIDRs such as 10.0.0.0/8 (IPv6 is denied, not allowed), got %q" (toString .)) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* The egress proxy (ADR 0042): on with run pods, and the only way out. */ -}}
{{- $ep := $rp.egressProxy -}}
{{- if not (kindIs "map" $ep) -}}
{{- fail "runPods.egressProxy must be a map (replicas, ports, allow, extraAllow, extraNoProxy, resources)" -}}
{{- end -}}
{{- if or (not (regexMatch "^[0-9]+$" (toString $ep.replicas))) (lt (int64 $ep.replicas) 1) -}}
{{- fail (printf "runPods.egressProxy.replicas must be a whole number of at least 1, got %q" (toString $ep.replicas)) -}}
{{- end -}}
{{- if or (not (kindIs "slice" $ep.ports)) (not $ep.ports) -}}
{{- fail "runPods.egressProxy.ports must be a non-empty list of port numbers (443 by default)" -}}
{{- end -}}
{{- range $ep.ports -}}
{{- if or (not (regexMatch "^[0-9]+$" (toString .))) (lt (int64 .) 1) (gt (int64 .) 65535) -}}
{{- fail (printf "runPods.egressProxy.ports entries must be port numbers from 1 to 65535, got %q" (toString .)) -}}
{{- end -}}
{{- end -}}
{{- range $name, $list := dict "allow" $ep.allow "extraAllow" $ep.extraAllow -}}
{{- if not (kindIs "slice" $list) -}}
{{- fail (printf "runPods.egressProxy.%s must be a list of host names, got %q" $name (toString $list)) -}}
{{- end -}}
{{- range $list -}}
{{- $host := lower (trim (toString .)) -}}
{{- if not (regexMatch "^[.]?[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?([.][a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)*$" $host) -}}
{{- fail (printf "runPods.egressProxy.%s entry %q is not a host name: write example.com for one host and .example.com for every subdomain of it (no scheme, port, path, wildcard or IP address)" $name (toString .)) -}}
{{- end -}}
{{- if regexMatch "(^|[.])[0-9]+$" $host -}}
{{- fail (printf "runPods.egressProxy.%s entry %q ends in digits only, which reads as an IP address, and the proxy refuses IP literals" $name (toString .)) -}}
{{- end -}}
{{- if regexMatch "^[.][^.]+$" $host -}}
{{- fail (printf "runPods.egressProxy.%s entry %q is a bare suffix, which would allow every host of a top-level domain: name the registrable domain, such as .example.com" $name (toString .)) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if not (include "coder.egressProxyAllowList" .) -}}
{{- fail "runPods.egressProxy.allow and extraAllow hold no host: the proxy refuses an empty allow-list (exit 78) and a run pod would reach nothing. Keep the defaults of allow, or list the hosts it needs" -}}
{{- end -}}
{{- if not (kindIs "slice" $ep.extraNoProxy) -}}
{{- fail (printf "runPods.egressProxy.extraNoProxy must be a list of names, got %q" (toString $ep.extraNoProxy)) -}}
{{- end -}}
{{- range $ep.extraNoProxy -}}
{{- if not (regexMatch "^[A-Za-z0-9.*:/_-]+$" (toString .)) -}}
{{- fail (printf "runPods.egressProxy.extraNoProxy entries are names for NO_PROXY, with no comma or space, got %q" (toString .)) -}}
{{- end -}}
{{- end -}}
{{- range $name := list "HTTPS_PROXY" "https_proxy" "HTTP_PROXY" "http_proxy" "NO_PROXY" "no_proxy" -}}
{{- if hasKey $rp.extraEnv $name -}}
{{- fail (printf "runPods.extraEnv sets %s: the chart sets the proxy variables of a run pod from runPods.egressProxy (the egress proxy is the only way out, ADR 0042); to add names that bypass it, use runPods.egressProxy.extraNoProxy" $name) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- /* cache.allowedClaims (ADR 0040, amended 2026-11-26): the claims a run pod may mount besides the work claim. */ -}}
{{- if not (kindIs "slice" .Values.cache.allowedClaims) -}}
{{- fail (printf "cache.allowedClaims must be a list of PersistentVolumeClaim names, got %q" (toString .Values.cache.allowedClaims)) -}}
{{- end -}}
{{- range .Values.cache.allowedClaims -}}
{{- $allowed := toString . -}}
{{- if or (gt (len $allowed) 253) (not (regexMatch "^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?(\\.[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?)*$" $allowed)) -}}
{{- fail (printf "cache.allowedClaims entries must be the names of PersistentVolumeClaims (dot-separated labels of lowercase letters, digits and -, each at most 63 characters), got %q" $allowed) -}}
{{- end -}}
{{- end -}}
{{- if and (gt (int .Values.replicaCount) 1) (include "coder.runsWorkers" .) (not $placement) -}}
{{- fail "replicaCount > 1 needs workspace.placement (shared, affinity or isolated): runs move between workers at every step, and without a placement a run that lands on a worker without its worktree forks into a second pull request (see deploy/coder/README.md, Workspace placement)" -}}
{{- end -}}
{{- if and (has $placement (list "shared" "affinity")) (not .Values.workspace.sharedVolume.existingClaim) (not .Values.workspace.sharedVolume.storageClass) -}}
{{- fail (printf "workspace.placement=%s mounts one ReadWriteMany volume: set workspace.sharedVolume.storageClass (a class that supports ReadWriteMany) or workspace.sharedVolume.existingClaim" $placement) -}}
{{- end -}}
{{- end -}}
