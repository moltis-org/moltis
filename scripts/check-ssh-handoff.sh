#!/usr/bin/env bash
# Usage: check-ssh-handoff.sh [probe-binary] [absolute-path-to-staged-moltis]
# Only disposable state. The credential stays in memory instead of the OS keychain.
set -euo pipefail
trap 'echo "SSH handoff check failed at line $LINENO" >&2' ERR
root=$(cd "$(dirname "$0")/.." && pwd)
probe_binary=${1:-}
gateway_bin=${2:-$(command -v moltis)}
[[ "$gateway_bin" == /* && -x "$gateway_bin" ]]
if [[ -z $probe_binary ]]; then
    (cd "$root/apps/desktop" && cargo build --locked --example ssh_handoff --no-default-features --features ssh)
    probe_binary="${CARGO_TARGET_DIR:-$root/apps/desktop/target}/debug/examples/ssh_handoff"
fi
[[ -x "$probe_binary" ]]
umask 077
dir=$(mktemp -d /tmp/moltis-ssh.XXXXXXXX)
server=
gateway=
cleanup() {
    for pid in "$server" "$gateway"; do
        if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$dir"
}
trap cleanup EXIT
port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }
ssh_port=$(port)
remote_port=$(port)
ssh-keygen -q -t ed25519 -N '' -f "$dir/host"
ssh-keygen -q -t ed25519 -N '' -f "$dir/client"
cat > "$dir/sshd_config" <<EOF
Port $ssh_port
ListenAddress 127.0.0.1
HostKey $dir/host
PidFile $dir/sshd.pid
AuthorizedKeysFile $dir/client.pub
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
AllowTcpForwarding local
PermitOpen 127.0.0.1:$remote_port
AllowAgentForwarding no
AllowStreamLocalForwarding no
MaxSessions 0
LogLevel ERROR
# The private directory lives under /tmp, outside the user's home.
StrictModes no
EOF
cat > "$dir/ssh_config" <<EOF
Host moltis-disposable
  HostName 127.0.0.1
  Port $ssh_port
  UserKnownHostsFile $dir/known_hosts
  GlobalKnownHostsFile /dev/null
  IdentityFile $dir/client
  IdentityAgent none
  AddKeysToAgent no
  IgnoreUnknown UseKeychain
  UseKeychain no
  IdentitiesOnly yes
  StrictHostKeyChecking no
EOF
printf '[127.0.0.1]:%s %s\n' "$ssh_port" "$(cat "$dir/host.pub")" > "$dir/known_hosts"
"$(command -v sshd)" -D -e -f "$dir/sshd_config" > "$dir/sshd.log" 2>&1 &
server=$!

mkdir "$dir/home" "$dir/state"
# Only these two fixed, provider-free chat commands run on the disposable host.
# The first must be running before SSH drops and cannot finish until it is gone.
cat > "$dir/inflight" <<'EOF'
#!/bin/sh
set -eu
cd "${0%/*}"
echo started >> started
for _ in $(seq 1 200); do
    if [ -f disconnected ]; then
        echo continued >> completed
        echo continued
        exit 0
    fi
    sleep 0.1
done
exit 1
EOF
cat > "$dir/scheduled" <<'EOF'
#!/bin/sh
set -eu
cd "${0%/*}"
test -f disconnected
echo scheduled >> fired
echo scheduled
EOF
chmod 700 "$dir/inflight" "$dir/scheduled"
cat > "$dir/state/moltis.toml" <<EOF
[tools.exec]
strict_allowlist = true
allowlist = ["$dir/inflight", "$dir/scheduled"]
[tools.exec.sandbox]
mode = "off"
EOF
base="http://127.0.0.1:$remote_port"
isolated=(env -i PATH=/usr/bin:/bin HOME="$dir/home" MOLTIS_CONFIG_DIR="$dir/state" MOLTIS_DATA_DIR="$dir/state")
options=(--bind 127.0.0.1 --port "$remote_port" --no-tls)
if "${isolated[@]}" "$gateway_bin" --help | grep -- '--no-open-browser' >/dev/null; then
    options+=(--no-open-browser)
fi
call() { curl -q --noproxy '*' --max-time 10 -fsS -H 'Content-Type: application/json' "$@"; }
start_gateway() {
    (
        cd "$dir"
        exec "${isolated[@]}" "$gateway_bin" "${options[@]}"
    ) > "$dir/gateway.log" 2>&1 &
    gateway=$!
    for _ in {1..120}; do
        kill -0 "$gateway" || return 1
        if call "$base/health" >/dev/null 2>&1; then return; fi
        sleep 0.25
    done
    echo "Disposable gateway did not become healthy" >&2
    return 1
}
start_gateway
kill -0 "$server" "$gateway"
call "$base/api/auth/status" | jq -e '.setup_complete == false' >/dev/null
# Supply the isolated configuration even though OpenSSH normally reads the
# system account's home regardless of HOME.
ssh_bin=$(command -v ssh)
cat > "$dir/ssh" <<EOF
#!/bin/sh
exec "$ssh_bin" -F "$dir/ssh_config" "\$@"
EOF
chmod 700 "$dir/ssh"
probe() {
    env -i PATH="$dir:/usr/bin:/bin" HOME="$dir/home" LC_ALL=C HTTP_PROXY=http://127.0.0.1:1 \
        "$probe_binary" "$dir/servers.json" "$@"
}
mv "$dir/known_hosts" "$dir/trusted"
printf 'unused' | probe untrusted "$remote_port"
[[ ! -e "$dir/known_hosts" ]]
cp "$dir/trusted" "$dir/known_hosts"
printf 'unused' | probe unconfigured "$remote_port"
setup_code=$(sed -nE 's/.*setup code: ([A-Z2-9]{8}).*/\1/p' "$dir/gateway.log" | tail -1)
password=$(openssl rand -hex 24)
printf '{"setup_code":"%s","password":"%s"}' "$setup_code" "$password" |
    call -c "$dir/cookie" --data-binary @- "$base/api/auth/setup" |
    jq -ej 'select(.ok == true) | .recovery_key // ""' > "$dir/recovery-key"
key=$(call -b "$dir/cookie" --data-binary '{"label":"disposable SSH proof","scopes":["operator.read","operator.write","operator.approvals","operator.admin"]}' "$base/api/auth/api-keys" | jq -er '.key | strings | select(length > 0)')
rm -f "$dir/cookie"
unset password setup_code
printf 'invalid' | probe invalid "$remote_port"
[[ ! -e "$dir/servers.json" ]]
status=0
first=$(printf '%s' "$key" | probe interrupt "$remote_port") || status=$?
[[ "$status" == 42 && -n "$first" ]]
jq -e --arg id "$first" '.last_used == null and (.servers | length) == 1 and .servers[0].id == $id' "$dir/servers.json" >/dev/null
resumed=$(printf '%s' "$key" | probe resume "$remote_port")
read -r service conn_id <<< "$resumed"
[[ "$service" == "moltis-desktop://$first" && -n "$conn_id" ]]
cp "$dir/servers.json" "$dir/expected.json"
# Interrupt the disposable daemon. A new process must recover the labeled session
# using only the saved profile and the same key verified at the handoff boundary.
kill -KILL "$gateway"
wait "$gateway" 2>/dev/null || true
gateway=
if [[ -s "$dir/recovery-key" ]]; then
    isolated+=("MOLTIS_VAULT_AUTO_UNSEAL_KEY_FILE=$dir/recovery-key")
else
    echo "Gateway setup returned no vault recovery key. Restarting without unseal credentials."
fi
start_gateway
call "$base/api/auth/status" | jq -e '.setup_complete and (.authenticated | not) and (.auth_disabled | not)' >/dev/null
printf '[127.0.0.1]:%s %s\n' "$ssh_port" "$(cat "$dir/client.pub")" > "$dir/known_hosts"
printf '%s' "$key" | probe changed-host "$service" "$conn_id"
cp "$dir/trusted" "$dir/known_hosts"
printf 'invalid' | probe wrong-key "$service" "$conn_id"
interrupted=$(printf '%s' "$key" | probe suspend "$service" "$conn_id")
read -r lost run job <<< "$interrupted"
[[ -n "$lost" && -n "$run" && -n "$job" ]]
[[ $(cat "$dir/started") == started && ! -e "$dir/completed" && ! -e "$dir/fired" ]]
touch "$dir/disconnected"
for _ in {1..150}; do
    kill -0 "$gateway"
    if [[ -s "$dir/completed" && -s "$dir/fired" ]]; then break; fi
    sleep 0.1
done
[[ $(cat "$dir/completed") == continued && $(cat "$dir/fired") == scheduled ]]
echo "SSH offline. The gateway finished the running chat task and executed the scheduled command."
for attempt in 1 2; do
    printf '%s' "$key" | probe recover "$service" "$conn_id" "$job" > "$dir/report"
    jq -e --arg lost "$lost" --arg run "$run" --arg job "$job" --arg name "ssh-proof-$first" '
        def one_turn($id; $output):
            ($id | type == "string" and length > 0) and
            (map(select(.role == "user").run_id) == [$id]) and
            (map(select(.role == "tool_result")) |
                length == 1 and .[0].run_id == $id and .[0].success and
                .[0].result.stdout == $output);
        .connection != $lost and
        (.history | one_turn($run; "continued\n")) and
        (.scheduled | one_turn(.[0].run_id; "scheduled\n")) and
        ([.jobs[] | select(.name == $name)] |
            length == 1 and .[0].id == $job and .[0].enabled == false and
            .[0].state.lastStatus == "ok" and .[0].state.nextRunAtMs == null) and
        (.runs | length == 1 and .[0].jobId == $job and .[0].status == "ok")
    ' "$dir/report" >/dev/null
    jq '{scheduled: .scheduled[0].run_id, runs}' "$dir/report" > "$dir/result-$attempt"
    lost=$(jq -er '.connection' "$dir/report")
    echo "Reconnect $attempt recovered one original chat run, one disabled job and one successful scheduled run."
done
cmp "$dir/result-1" "$dir/result-2"
[[ $(cat "$dir/started") == started && $(cat "$dir/completed") == continued && $(cat "$dir/fired") == scheduled ]]
cmp "$dir/expected.json" "$dir/servers.json"
du -sk "$dir" | awk '{print "Disposable state (KiB):", $1}'
echo "Verified SSH trust, interrupted handoff, daemon restart, unchanged profile and original labeled session on a new WebSocket."
