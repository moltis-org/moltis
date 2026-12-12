#!/usr/bin/env bash
# Exercise the published gateway and a container replacement on disposable storage.
set -euo pipefail
trap 'echo "Upgrade check failed at line $LINENO" >&2' ERR

: "${MOLTIS_VERSION:?set the initial Moltis release tag}"
upgrade_version=${1:?pass the upgrade release tag}
root=$(cd "$(dirname "$0")/.." && pwd)
project=$(mktemp -d)
compose=(docker compose -p "moltis-test-$(basename "$project" | tr '[:upper:].' '[:lower:]-')" -f "$root/deploy/compose.ssh.yml")
cleanup() {
    "${compose[@]}" down --volumes
    rm -f "$project/cookies" "$project/recovery-key"
    rmdir "$project"
}
trap cleanup EXIT
# Let Docker pick a free port, then keep that endpoint through replacement.
export MOLTIS_SSH_PORT=0
"${compose[@]}" up -d --wait --wait-timeout 100
probe() {
    addr=$("${compose[@]}" port moltis 13131)
    [[ "$addr" == 127.0.0.1:* ]]
    curl --fail --silent --max-time 5 "http://$addr/health" >/dev/null
}
probe
original_addr=$addr
export MOLTIS_SSH_PORT="${addr##*:}"
before=$("${compose[@]}" ps -q moltis)
setup_code=$("${compose[@]}" logs --no-color moltis | sed -nE 's/.*setup code: ([A-Z2-9]{8}).*/\1/p' | tail -1)
[[ -n "$setup_code" ]]
password=$(openssl rand -hex 24)
printf '{"setup_code":"%s","password":"%s"}' "$setup_code" "$password" |
    curl -fsS -c "$project/cookies" -H 'Content-Type: application/json' \
        --data-binary @- "http://$addr/api/auth/setup" |
    jq -er '.recovery_key | strings | select(length > 0)' > "$project/recovery-key"
# The test directory is mode 0700. The service UID must read its mounted file.
chmod 0444 "$project/recovery-key"
rpc() {
    curl -fsS -b "$project/cookies" -H 'Content-Type: application/json' \
        --data-binary "$1" "http://$addr/api/rpc"
}
rpc '{"method":"sessions.resolve","params":{"key":"upgrade-check"}}' | jq -e '.ok' >/dev/null
rpc '{"method":"sessions.patch","params":{"key":"upgrade-check","label":"Before upgrade"}}' | jq -e '.ok' >/dev/null
# The Teams webhook channel can load its settings without contacting a provider.
rpc '{
    "method":"channels.add",
    "params":{"type":"msteams","account_id":"upgrade-test","config":{
        "app_id":"offline-upgrade-test","app_password":"disposable-fixture",
        "group_policy":"disabled","dm_policy":"disabled"
    }}
}' | jq -e '.ok' >/dev/null
# Desktop keeps this credential locally while the gateway container is replaced.
desktop_key=$(curl -fsS -b "$project/cookies" -H 'Content-Type: application/json' \
    --data-binary '{"label":"Moltis Desktop (upgrade test)","scopes":["operator.read","operator.write","operator.approvals","operator.admin"]}' \
    "http://$addr/api/auth/api-keys" | jq -er '.key | strings | select(length > 0)')
export MOLTIS_RECOVERY_KEY_FILE="$project/recovery-key"
compose+=(-f "$root/deploy/compose.ssh-unseal.yml")
export MOLTIS_VERSION="$upgrade_version"
"${compose[@]}" up -d --force-recreate --wait --wait-timeout 100
probe
[[ "$addr" == "$original_addr" ]]
after=$("${compose[@]}" ps -q moltis)
[[ -n "$after" && "$before" != "$after" ]]
# A fresh client reconnects at the saved endpoint using only its pre-upgrade key.
session_request='{"method":"sessions.resolve","params":{"key":"upgrade-check"}}'
url="http://$original_addr/api/rpc"
anonymous_status=$(curl -sS -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' \
    --data-binary "$session_request" "$url")
if [[ "$anonymous_status" != 401 ]]; then
    echo "Anonymous session lookup returned HTTP $anonymous_status" >&2
    exit 1
fi
desktop_rpc() {
    printf 'Authorization: Bearer %s\n' "$desktop_key" |
        curl -fsS -H @- -H 'Content-Type: application/json' --data-binary "$1" "$url"
}
desktop_rpc "$session_request" | jq -e '.ok and .payload.entry.label == "Before upgrade"' >/dev/null
desktop_rpc '{"method":"channels.list"}' |
    jq -e '.ok and any(.payload.channels[];
        .account_id == "upgrade-test" and .type == "msteams" and
        .config.dm_policy == "disabled" and .config.group_policy == "disabled")' >/dev/null
printf '{"password":"%s"}' "$password" |
    curl -fsS -c "$project/cookies" -H 'Content-Type: application/json' \
        --data-binary @- "http://$addr/api/auth/login" >/dev/null
rpc '{"method":"sessions.resolve","params":{"key":"upgrade-check"}}' |
    jq -e '.ok and .payload.entry.label == "Before upgrade"' >/dev/null
"${compose[@]}" up -d --wait --wait-timeout 100
[[ "$after" == "$("${compose[@]}" ps -q moltis)" ]]
