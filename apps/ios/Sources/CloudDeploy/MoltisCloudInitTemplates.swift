import Foundation

extension MoltisCloudInit {
    // swiftlint:disable function_parameter_count
    static func setupScript(
        serverName: String,
        domain: String,
        bootstrapSecret: String,
        deviceLabel: String,
        prepullSandboxImage: Bool,
        enableHeadlessBrowser: Bool
    ) -> String {
        let prepullSandboxFlag = prepullSandboxImage ? "1" : "0"
        let browserFlag = enableHeadlessBrowser ? "1" : "0"
        return [
            setupHeader(
                serverName: serverName,
                domain: domain,
                bootstrapSecret: bootstrapSecret,
                deviceLabel: deviceLabel,
                prepullSandboxFlag: prepullSandboxFlag,
                browserFlag: browserFlag
            ),
            statusWriterSnippet,
            firewallAndDockerSnippet,
            gatewayAndPairSnippet
        ].joined(separator: "\n")
    }

    private static func setupHeader(
        serverName: String,
        domain: String,
        bootstrapSecret: String,
        deviceLabel: String,
        prepullSandboxFlag: String,
        browserFlag: String
    ) -> String {
        """
        #!/bin/bash
        set -Eeuo pipefail
        export HOME=/root
        export DEBIAN_FRONTEND=noninteractive

        SERVER_NAME='\(serverName)'
        CUSTOM_DOMAIN='\(domain)'
        BOOTSTRAP_SECRET='\(bootstrapSecret)'
        DEVICE_LABEL='\(deviceLabel)'
        PREPULL_SANDBOX='\(prepullSandboxFlag)'
        ENABLE_BROWSER='\(browserFlag)'
        SANDBOX_IMAGE='\(sandboxImage)'
        BROWSER_IMAGE='\(browserImage)'

        mkdir -p /opt/moltis/bootstrap/steps
        chmod 755 /opt/moltis
        chmod 700 /opt/moltis/bootstrap /opt/moltis/bootstrap/steps
        chmod -R go-rwx /var/lib/cloud/instance /var/lib/cloud/instances /opt/moltis/setup.sh 2>/dev/null || true
        """
    }
    // swiftlint:enable function_parameter_count

    private static let statusWriterSnippet = """
    write_status() {
      (
        flock -x 9
        python3 - "${1:-}" "${2:-}" "${3:-}" "${4:-}" <<'PY'
    import json, os, sys
    step_id, step_state, msg, err = sys.argv[1:5]
    steps_dir = "/opt/moltis/bootstrap/steps"
    order = [
        ("firewall", "Configure firewall & network"),
        ("docker", "Install Docker engine"),
        ("https", "Start Caddy automatic HTTPS"),
        ("moltis", "Pull & launch Moltis gateway"),
        ("pair", "Provision iOS API credentials"),
        ("ready", "Publish connection info"),
    ]
    if step_id:
        with open(os.path.join(steps_dir, step_id + ".state"), "w") as fh:
            fh.write(step_state)
    if msg:
        with open(os.path.join(steps_dir, "_message"), "w") as fh:
            fh.write(msg)
    if err:
        with open(os.path.join(steps_dir, "_error"), "w") as fh:
            fh.write(err)
    def read_file(name, default=""):
        path = os.path.join(steps_dir, name)
        return open(path).read().strip() if os.path.exists(path) else default
    steps = []
    done_count = 0
    running_count = 0
    failed = False
    for sid, label in order:
        st = read_file(sid + ".state", "pending")
        if st == "done":
            done_count += 1
        elif st == "running":
            running_count += 1
        elif st == "failed":
            failed = True
        steps.append({"id": sid, "label": label, "state": st})
    err_text = read_file("_error") or None
    if err_text:
        failed = True
    pct = min(100, int((done_count * 100 + running_count * 35) / len(order)))
    if failed:
        phase = "failed"
    elif done_count == len(order):
        phase = "ready"
        pct = 100
    elif read_file("pair.state") == "running":
        phase = "pairing"
    else:
        phase = "installing"
    payload = {
        "phase": phase,
        "message": read_file("_message", "Setting up Moltis server..."),
        "progress": pct,
        "steps": steps,
        "error": err_text,
    }
    tmp = "/opt/moltis/bootstrap/status.json.tmp"
    dst = "/opt/moltis/bootstrap/status.json"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o644)
    with os.fdopen(fd, "w") as fh:
        json.dump(payload, fh)
    os.replace(tmp, dst)
    PY
      ) 9>/opt/moltis/bootstrap/.status.lock
    }

    STEP_ID="firewall"
    trap 'write_status "${STEP_ID:-setup}" failed "" "Setup failed at ${STEP_ID:-setup} (line $LINENO)" || true' ERR
    """

    private static let firewallAndDockerSnippet = """
    hostnamectl set-hostname "$SERVER_NAME" || hostname "$SERVER_NAME" || true
    if [ -n "$CUSTOM_DOMAIN" ]; then
      DOMAIN="$CUSTOM_DOMAIN"
    else
      IP=$(curl -fsS --max-time 3 \\
        http://169.254.169.254/metadata/v1/interfaces/public/0/ipv4/address 2>/dev/null \\
        || curl -fsS --max-time 5 https://api.ipify.org 2>/dev/null \\
        || curl -fsS --max-time 5 https://ifconfig.me/ip)
      DOMAIN="$(echo "$IP" | tr -d '[:space:]' | tr . -).sslip.io"
    fi
    SERVER_URL="https://${DOMAIN}"

    write_status firewall running "Configuring firewall & network..."
    if [ ! -f /swapfile ] && [ "$(swapon --show --noheadings | wc -l)" -eq 0 ]; then
      fallocate -l 2G /swapfile 2>/dev/null \\
        || dd if=/dev/zero of=/swapfile bs=1M count=2048 status=none
      chmod 600 /swapfile
      mkswap /swapfile >/dev/null
      swapon /swapfile
      grep -q '^/swapfile ' /etc/fstab || echo '/swapfile none swap sw 0 0' >> /etc/fstab
      sysctl -w vm.swappiness=10 >/dev/null 2>&1 || true
      echo 'vm.swappiness=10' > /etc/sysctl.d/99-moltis-swap.conf
    fi
    iptables -C OUTPUT -d 169.254.169.254 -m owner ! --uid-owner 0 -j REJECT 2>/dev/null \\
      || iptables -I OUTPUT -d 169.254.169.254 -m owner ! --uid-owner 0 -j REJECT || true
    ufw default deny incoming >/dev/null 2>&1 || true
    ufw allow 22/tcp >/dev/null 2>&1 || true
    ufw allow 80/tcp >/dev/null 2>&1 || true
    ufw allow 443/tcp >/dev/null 2>&1 || true
    ufw --force enable >/dev/null 2>&1 || true
    write_status firewall done "Firewall active; installing Docker..."

    STEP_ID="docker"
    write_status docker running "Installing Docker & Compose..."
    apt-get update -qq
    apt-get install -y --no-install-recommends docker.io docker-compose-v2 curl openssl python3
    systemctl enable --now docker
    DOCKER_GW=$(ip -4 -o addr show dev docker0 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n1)
    DOCKER_GW=${DOCKER_GW:-172.17.0.1}
    # Allow only Moltis (static IP 172.28.0.3) to reach sibling browserless ports on docker0
    # when hairpin traffic on moltis-net hits docker-proxy on INPUT instead of DNAT.
    ufw allow in from \(moltisStaticIP) to "$DOCKER_GW" port 32768:60999 proto tcp >/dev/null 2>&1 || true
    cat <<'FW_EOF' > /usr/local/sbin/moltis-docker-firewall.sh
    #!/bin/sh
    set -eu
    iptables -C OUTPUT -d 169.254.169.254 -m owner ! --uid-owner 0 -j REJECT 2>/dev/null \\
      || iptables -I OUTPUT 1 -d 169.254.169.254 -m owner ! --uid-owner 0 -j REJECT
    iptables -N DOCKER-USER 2>/dev/null || true
    iptables -F DOCKER-USER
    # Block cloud metadata endpoint from all containers (moltis, caddy, browser, sandboxes)
    iptables -A DOCKER-USER -d 169.254.169.254 -j REJECT
    # Allow replies to container-initiated outbound connections
    iptables -A DOCKER-USER -m conntrack --ctstate ESTABLISHED,RELATED -j RETURN
    # Allow internal Docker bridge / container-outbound traffic
    iptables -A DOCKER-USER -i docker0 -j RETURN
    iptables -A DOCKER-USER -i br-+ -j RETURN
    # Allow public HTTP/HTTPS ingress only to Caddy's static IP
    iptables -A DOCKER-USER -d \(caddyStaticIP) -p tcp -m multiport --dports 80,443 -j RETURN
    # Drop all other unsolicited external ingress to Docker-published ports
    # (blocks external access to ephemeral browserless/chrome ports bypassing UFW)
    iptables -A DOCKER-USER -j DROP
    FW_EOF
    chmod 755 /usr/local/sbin/moltis-docker-firewall.sh
    cat <<'UNIT_EOF' > /etc/systemd/system/moltis-docker-firewall.service
    [Unit]
    Description=Harden Docker ingress and block cloud metadata from containers
    After=network-online.target docker.service ufw.service
    Wants=docker.service

    [Service]
    Type=oneshot
    RemainAfterExit=yes
    ExecStart=/usr/local/sbin/moltis-docker-firewall.sh

    [Install]
    WantedBy=multi-user.target
    UNIT_EOF
    systemctl daemon-reload
    systemctl enable --now moltis-docker-firewall.service
    write_status docker done "Docker ready; starting HTTPS..."

    STEP_ID="https"
    write_status https running "Starting Caddy automatic HTTPS..."
    cd /opt/moltis
    umask 077
    MOLTIS_PASSWORD=$(openssl rand -base64 24 | tr -d '/+=\n')
    printf 'MOLTIS_PASSWORD=%s\\n' "$MOLTIS_PASSWORD" > .env
    chmod 600 .env
    printf 'MOLTIS_DOMAIN=%s\\nBOOTSTRAP_SECRET=%s\\n' "$DOMAIN" "$BOOTSTRAP_SECRET" > compose.env
    chmod 600 compose.env
    chmod 755 /opt/moltis/bootstrap
    docker compose --env-file compose.env up -d caddy
    write_status https done "HTTPS ready; pulling Moltis..."
    """

    private static let gatewayAndPairSnippet = """
    STEP_ID="moltis"
    write_status moltis running "Pulling & starting Moltis gateway..."
    docker compose --env-file compose.env pull moltis
    docker compose --env-file compose.env up -d moltis

    write_status moltis running "Waiting for the gateway to start. First launch can take several minutes."
    # Report a slow start after 5 minutes, but keep waiting so Resume Pairing can
    # still collect credentials once the gateway comes up.
    report_at=$((SECONDS + 300))
    give_up_at=$((SECONDS + 3600))
    reported=0
    until curl -fsS --max-time 2 http://127.0.0.1:13131/health >/dev/null 2>&1; do
      if (( SECONDS >= give_up_at )); then
        write_status moltis failed "" "Gateway did not start within an hour. Check the Moltis container logs."
        exit 1
      fi
      if (( reported == 0 && SECONDS >= report_at )); then
        write_status moltis failed "" "Gateway is still starting after 5 minutes. Try Resume Pairing in a few minutes."
        reported=1
      fi
      sleep 2
    done
    rm -f /opt/moltis/bootstrap/steps/_error
    write_status moltis done "Moltis gateway online; provisioning iOS key..."

    STEP_ID="pair"
    write_status pair running "Provisioning scoped iOS API key..."
    COOKIE_JAR=$(mktemp)
    chmod 600 "$COOKIE_JAR"
    LOGIN_BODY=$(MOLTIS_PW="$MOLTIS_PASSWORD" python3 - <<'PY'
    import json, os
    print(json.dumps({"password": os.environ["MOLTIS_PW"]}))
    PY
    )
    curl -fsS -c "$COOKIE_JAR" -H 'Content-Type: application/json' \\
      -d "$LOGIN_BODY" http://127.0.0.1:13131/api/auth/login >/dev/null

    KEY_BODY=$(python3 - "$DEVICE_LABEL" <<'PY'
    import json, sys
    print(json.dumps({
        "label": "Moltis iOS (" + sys.argv[1] + ")",
        "scopes": ["operator.read", "operator.write", "operator.approvals"],
    }))
    PY
    )
    KEY_RESP=$(curl -fsS -b "$COOKIE_JAR" -H 'Content-Type: application/json' \\
      -d "$KEY_BODY" http://127.0.0.1:13131/api/auth/api-keys)
    rm -f "$COOKIE_JAR"

    API_KEY=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["key"])' <<<"$KEY_RESP")
    if [ -z "$API_KEY" ]; then
      echo "Failed to create iOS API key" >&2
      exit 1
    fi
    write_status pair done "API key provisioned"

    STEP_ID="ready"
    write_status ready running "Publishing encrypted bootstrap credentials..."
    MOLTIS_PW="$MOLTIS_PASSWORD" MOLTIS_API_KEY="$API_KEY" python3 - "$SERVER_NAME" "$SERVER_URL" <<'PY'
    import json, os, sys
    name, url = sys.argv[1:3]
    payload = {
        "server_name": name,
        "server_url": url,
        "api_key": os.environ["MOLTIS_API_KEY"],
        "admin_password": os.environ["MOLTIS_PW"],
    }
    tmp = "/opt/moltis/bootstrap/info.json.tmp"
    dst = "/opt/moltis/bootstrap/info.json"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as fh:
        json.dump(payload, fh)
    os.replace(tmp, dst)
    PY
    write_status ready done "Moltis assistant is live"

    rm -f /var/lib/cloud/instance/user-data* /var/lib/cloud/instances/*/user-data* \\
      /opt/moltis/setup.sh 2>/dev/null || true
    systemd-run --unit=moltis-bootstrap-shred --on-active=15m \\
      /bin/sh -c 'rm -rf /opt/moltis/bootstrap' || true

    if [ "$PREPULL_SANDBOX" = "1" ] || [ "$ENABLE_BROWSER" = "1" ]; then
      nohup /bin/sh -c '
        [ "'"$PREPULL_SANDBOX"'" = "1" ] && docker pull "'"$SANDBOX_IMAGE"'" || true
        [ "'"$ENABLE_BROWSER"'" = "1" ] && docker pull "'"$BROWSER_IMAGE"'" || true
      ' >/var/log/moltis-prepull.log 2>&1 &
    fi
    """
}
