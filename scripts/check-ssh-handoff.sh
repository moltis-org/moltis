#!/usr/bin/env bash
# Exercise real OpenSSH and a disposable installed Moltis. Never use personal
# host files, shell sessions, a cloud account or the OS keychain.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
probe_binary=${1:-}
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
  IdentitiesOnly yes
  StrictHostKeyChecking no
EOF
printf '[127.0.0.1]:%s %s\n' "$ssh_port" "$(cat "$dir/host.pub")" > "$dir/known_hosts"
"$(command -v sshd)" -D -e -f "$dir/sshd_config" > "$dir/sshd.log" 2>&1 &
server=$!

mkdir "$dir/home" "$dir/state"
gateway_bin=$(command -v moltis)
(
    cd "$dir"
    exec env -i PATH=/usr/bin:/bin HOME="$dir/home" MOLTIS_CONFIG_DIR="$dir/state" MOLTIS_DATA_DIR="$dir/state" "$gateway_bin" --bind 127.0.0.1 --port "$remote_port" --no-tls
) > "$dir/gateway.log" 2>&1 &
gateway=$!
base="http://127.0.0.1:$remote_port"
for _ in {1..120}; do
    if curl -q --noproxy '*' -fsS "$base/health" >/dev/null 2>&1; then break; fi
    kill -0 "$gateway" || exit 1
    sleep 0.25
done
call() { curl -q --noproxy '*' -fsS -H 'Content-Type: application/json' "$@"; }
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
    PATH="$dir:$PATH" LC_ALL=C HTTP_PROXY=http://127.0.0.1:1 NO_PROXY='' no_proxy='' \
        "$probe_binary" "$dir/servers.json" "$remote_port" "$1"
}
mv "$dir/known_hosts" "$dir/trusted"
printf 'unused' | probe untrusted
[[ ! -e "$dir/known_hosts" ]]
cp "$dir/trusted" "$dir/known_hosts"
printf 'unused' | probe unconfigured
setup_code=$(sed -nE 's/.*setup code: ([A-Z2-9]{8}).*/\1/p' "$dir/gateway.log" | tail -1)
password=$(openssl rand -hex 24)
printf '{"setup_code":"%s","password":"%s"}' "$setup_code" "$password" | call -c "$dir/cookie" --data-binary @- "$base/api/auth/setup" >/dev/null
key=$(call -b "$dir/cookie" --data-binary '{"label":"disposable SSH proof","scopes":["operator.read","operator.write","operator.approvals","operator.admin"]}' "$base/api/auth/api-keys" | jq -er '.key | strings | select(length > 0)')
printf 'invalid' | probe invalid
[[ ! -e "$dir/servers.json" ]]
status=0
first=$(printf '%s' "$key" | probe interrupt) || status=$?
[[ "$status" == 42 && -n "$first" ]]
jq -e --arg id "$first" '.last_used == null and (.servers | length) == 1 and .servers[0].id == $id' "$dir/servers.json" >/dev/null
resumed=$(printf '%s' "$key" | probe resume)
[[ "$resumed" == "$first" ]]
printf '[127.0.0.1]:%s %s\n' "$ssh_port" "$(cat "$dir/client.pub")" > "$dir/known_hosts"
printf '%s' "$key" | probe untrusted
cp "$dir/trusted" "$dir/known_hosts"
again=$(printf '%s' "$key" | probe resume)
[[ "$again" == "$first" ]]
echo "Verified SSH trust, gateway authentication, interrupted handoff and WebSocket reconnect."
