# External Agents

Moltis can bind a chat session to an external CLI coding agent. When a session is bound, `chat.send` persists the user turn in Moltis, sends the prompt and recent session context to the external process, streams the CLI output back to the web UI, and persists the assistant response.

ACP, the Agent Client Protocol, is a JSON-RPC protocol for connecting editor or coding agents to a host application. Moltis can run ACP-compatible command-line agents as external agents, route their permission prompts through Moltis approvals, and show them alongside provider-backed models in the chat composer selector as `ACP: <agent>`. The canonical ACP agent catalog is https://agentclientprotocol.com/get-started/agents.

Supported agent kinds:

| Kind | Default command | Notes |
|------|-----------------|-------|
| `claude-code` | `claude -p --output-format json` | Print mode with `session_id` capture; later turns add `--resume <id>`. |
| `codex` | `codex app-server` | Persistent app-server process; Moltis reuses the Codex `threadId` across turns. |
| `acp` | `acp` | Persistent ACP JSON-RPC stdio session configured by `[external_agents.agents.acp]`. |
| `acp-copilot` | `copilot --acp` | Named ACP session shown as `ACP: Copilot` in the chat model selector. |
| `acp-codex` | `codex-acp` | Codex via Zed's ACP adapter, shown as `ACP: Codex`. |
| `acp-claude` | `claude-agent-acp` | Claude Agent SDK via https://github.com/agentclientprotocol/claude-agent-acp, shown as `ACP: Claude`. |
| `acp-pi` | `pi-acp` | Pi via the `pi-acp` adapter, shown as `ACP: Pi`. |
| `acp-opencode` | `opencode acp` | Named ACP session shown as `ACP: opencode` in the chat model selector. |
| `acp-gemini` | `gemini --experimental-acp` | Named ACP session shown as `ACP: Gemini` in the chat model selector. |
| `acp-augment` | `auggie --acp` | Augment/Auggie ACP mode. |
| `acp-kiro` | `kiro-cli acp` | Kiro CLI ACP mode. |
| `acp-openclaw` | `openclaw acp` | OpenClaw ACP bridge. |
| `acp-openhands` | `openhands acp` | OpenHands CLI ACP mode. |
| `acp-kimi` | `kimi acp` | Kimi CLI ACP mode. |
| `acp-minimax-code` | `mcode acp` | MiniMax Code ACP mode. |
| `acp-stakpak` | `stakpak acp` | Stakpak ACP mode. |
| `acp-fast-agent` | `fast-agent-acp` | fast-agent ACP server. |
| `acp-antigravity` | `agy acp` | Google Antigravity CLI. A standalone `agy` in `~/.local/bin` is preferred over an IDE launcher with the same name. |
| `acp-muse` | `muse acp` | Muse Code CLI. |

## Default ACP detection

External agent discovery is enabled by default. Moltis checks for the built-in ACP agent commands on `$PATH` and, because the gateway often runs as a service whose `$PATH` is minimal, also in common per-user install directories: `~/.local/bin`, `~/.cargo/bin`, `~/.bun/bin`, `~/.npm-global/bin`, `~/.opencode/bin`, `~/.volta/bin`, mise and asdf shims, `/opt/homebrew/bin`, and `/usr/local/bin`. Agents are launched by their resolved absolute path, with that extended search path as their `PATH` (unless the agent's `env` sets `PATH`), so npm-installed adapters can find `node`:

| Selector label | Config key | Command checked |
|----------------|------------|-----------------|
| `ACP: Copilot` | `acp-copilot` | `copilot --acp` |
| `ACP: Codex` | `acp-codex` | `codex-acp` |
| `ACP: Claude` | `acp-claude` | `claude-agent-acp` |
| `ACP: Pi` | `acp-pi` | `pi-acp` |
| `ACP: opencode` | `acp-opencode` | `opencode acp` |
| `ACP: Gemini` | `acp-gemini` | `gemini --experimental-acp` |
| `ACP: Augment` | `acp-augment` | `auggie --acp` |
| `ACP: Kiro` | `acp-kiro` | `kiro-cli acp` |
| `ACP: OpenClaw` | `acp-openclaw` | `openclaw acp` |
| `ACP: OpenHands` | `acp-openhands` | `openhands acp` |
| `ACP: Kimi` | `acp-kimi` | `kimi acp` |
| `ACP: MiniMax Code` | `acp-minimax-code` | `mcode acp` |
| `ACP: Stakpak` | `acp-stakpak` | `stakpak acp` |
| `ACP: fast-agent` | `acp-fast-agent` | `fast-agent-acp` |
| `ACP: Antigravity` | `acp-antigravity` | `agy acp` |
| `ACP: Muse Code` | `acp-muse` | `muse acp` |

Installed ACP agents appear automatically alongside normal models in each chat session's composer selector. Missing commands are hidden, so a fresh install with no ACP agents available continues to show only provider-backed models.

Default detection only checks whether the named command exists on that search path; it does not verify the binary publisher or installation source. Only install ACP agents from trusted sources, keep untrusted directories out of the service `$PATH`, and use explicit `binary = "/absolute/path/to/agent"` overrides when you want to pin the executable Moltis may launch after a user selects that agent for a session.

If you want to disable all external agent discovery, set:

```toml
[external_agents]
enabled = false
```

After changing `moltis.toml`, restart Moltis so the gateway reloads the external agent registry.

## Add ACP agents

Use the named ACP keys when you need to override the auto-detected defaults. Each entry can override the executable path, startup args, environment variables, working directory, timeout, and tmux behavior.

```toml
[external_agents]
enabled = true

[external_agents.agents.acp-copilot]
binary = "copilot"                  # or an absolute path
args = ["--acp"]

[external_agents.agents.acp-codex]
binary = "codex-acp"
args = []

[external_agents.agents.acp-claude]
binary = "claude-agent-acp"          # npm package: @agentclientprotocol/claude-agent-acp
args = []

[external_agents.agents.acp-pi]
binary = "pi-acp"
args = []

[external_agents.agents.acp-opencode]
binary = "opencode"
args = ["acp"]

[external_agents.agents.acp-gemini]
binary = "gemini"
args = ["--experimental-acp"]

[external_agents.agents.acp-augment]
binary = "auggie"
args = ["--acp"]

[external_agents.agents.acp-kiro]
binary = "kiro-cli"
args = ["acp"]

[external_agents.agents.acp-openclaw]
binary = "openclaw"
args = ["acp"]

[external_agents.agents.acp-openhands]
binary = "openhands"
args = ["acp"]

[external_agents.agents.acp-kimi]
binary = "kimi"
args = ["acp"]

[external_agents.agents.acp-minimax-code]
binary = "mcode"
args = ["acp"]

[external_agents.agents.acp-stakpak]
binary = "stakpak"
args = ["acp"]

[external_agents.agents.acp-fast-agent]
binary = "fast-agent-acp"
args = []

[external_agents.agents.acp-antigravity]
binary = "agy"
args = ["acp"]

[external_agents.agents.acp-muse]
binary = "muse"
args = ["acp"]
```

Claude ACP support is not provided by plain `claude`; Moltis detects the separate `claude-agent-acp` adapter binary. Install it from the upstream package/repository and ensure that binary is on the Moltis service `$PATH`, or set `binary = "/absolute/path/to/claude-agent-acp"`.

MiniMax Code is available as the `@minimax-ai/code` npm package. Once its `mcode` binary is on the Moltis service `$PATH`, Moltis detects it automatically and launches `mcode acp` when selected.

Cursor CLI supports ACP with `agent acp`, but Moltis does not auto-detect it because `agent` is a generic executable name that can collide with unrelated tools. Configure Cursor manually with the generic `acp` entry and an absolute `binary` path if you want to use it.

For advanced/manual ACP servers that are not one of the named options, use the generic `acp` kind:

```toml
[external_agents]
enabled = true

[external_agents.agents.acp]
binary = "/path/to/acp-agent"
args = ["--stdio"]
```

You can pass additional environment variables to an ACP agent without putting them in the global process environment:

```toml
[external_agents.agents.acp-copilot]
binary = "/opt/acp/copilot-agent"
working_dir = "/srv/my-project"
timeout_secs = 300

[external_agents.agents.acp-copilot.env]
COPILOT_AGENT_MODE = "workspace"
```

## Add native CLI agents

Moltis also supports native, non-ACP external agent integrations:

```toml
[external_agents]
enabled = true

[external_agents.agents.claude-code]
binary = "claude"
timeout_secs = 300

[external_agents.agents.codex]
binary = "codex"
```

## Install and sign in agents remotely

The iOS app (or any operator client) can install coding agents on the gateway host and sign them in headlessly, so you can use your ChatGPT, Claude, Google AI, GitHub Copilot, Kimi, or Muse subscriptions through those agents without a terminal on the host.

Agents are grouped by login identity. For example `claude` covers both `acp-claude` and the native `claude-code` kind, and `codex` covers `acp-codex` and `codex`.

The catalog lists subscription-backed agents first:

| Id | Membership | Kinds | One-tap install | Sign-in methods |
|----|------------|-------|-----------------|-----------------|
| `codex` | ChatGPT Plus/Pro | `acp-codex`, `codex` | `@openai/codex` + `codex-acp` | Sign in with ChatGPT (device code, `codex login --device-auth`), OpenAI API key |
| `claude` | Claude Pro/Max | `acp-claude`, `claude-code` | Claude CLI + `claude-agent-acp` | Claude account (`claude auth login`, paste code), Anthropic API key |
| `antigravity` | Google AI Pro/Ultra | `acp-antigravity` | no, install the standalone `agy` CLI yourself | Sign in with Google (`agy acp --login`) |
| `copilot` | GitHub Copilot | `acp-copilot` | `@github/copilot` | GitHub device code (`copilot login`), GitHub token |
| `gemini` | none (API key only from a client) | `acp-gemini` | `@google/gemini-cli` | Gemini API key (Google sign-in: run `gemini` once on the host) |
| `kimi` | Kimi | `acp-kimi` | `kimi-cli` via `uv` | Kimi device code, Kimi API key |
| `muse` | Muse | `acp-muse` | no, install the `muse` CLI yourself | Sign in with Muse (`muse login`, paste code), Muse API key |
| `opencode` | none | `acp-opencode`, `opencode` | OpenCode binary | Provider API key, `opencode auth login` |
| `pi` | none | `acp-pi`, `pi-agent` | `pi-coding-agent` + `pi-acp` | Provider API key |
| `augment`, `kiro`, `openclaw`, `openhands`, `minimax-code`, `stakpak`, `fast-agent` | none | matching `acp-*` kind | no | none (a login hint explains the manual steps) |

The membership column is reported as `membership` in the catalog and in `external_agents.list`, so clients can show a Memberships list. It is `null` for agents that can only use API keys or manual host setup. Gemini is `null` because its Google sign-in only runs inside the interactive agent, which Moltis never drives from a client.

Antigravity notes: Moltis searches `~/.local/bin` (and, on macOS, `/opt/homebrew/bin` and `/usr/local/bin`) for `agy` before the rest of `$PATH`, because the Antigravity IDE can install a launcher with the same name that may not speak ACP. Check `agy acp --help` on the host. Signed-in state comes from `GEMINI_API_KEY`, `~/.gemini/antigravity/credentials.json`, or `~/.gemini/oauth_creds.json`. Sign-in links are only shown for `accounts.google.com` and `google.com`; for Muse, only for `muse.ai`. Muse credentials are read from `MUSE_API_KEY` or `~/.muse/credentials.json`.

### How installs work

- Install recipes are fixed in the Moltis binary. Native binaries are downloaded at pinned versions and verified against pinned SHA-256 digests; npm packages are pinned and installed with `--ignore-scripts`. No remote install script is ever piped into a shell.
- Agents install into `$HOME/.local` without `sudo`. npm-based agents (`claude`, `codex`, `copilot`, `gemini`, `pi`) need Node.js and `npm` on the host; if `npm` is missing the install fails with a message saying so. `curl` and `sha256sum` (or `shasum`) are also required.
- Each install is limited to 10 minutes, and at most two run at once. On timeout the whole process tree is killed.

### How sign-in works

- OAuth and device-code methods run the agent's own login CLI on the host with no browser. Moltis reads its output, strips terminal escapes, and only shows sign-in links whose host is on that agent's allowlist (for example `claude.ai`/`anthropic.com` for Claude, `openai.com`/`chatgpt.com` for Codex, `github.com` for Copilot). Lookalike hosts, custom ports, and `user@host` URLs are rejected. Device codes such as `ABCD-1234` are shown separately. A pasted authorization code is forwarded to the CLI's stdin only after the CLI has prompted for one, and only as a single token of URL-safe characters (no spaces or control characters). Agents whose sign-in runs inside the interactive agent itself (Gemini) offer only an API key, so pasted text can never reach an agent that can run tools.
- A sign-in is treated as done when the CLI exits successfully or when the agent's credential files appear. Unfinished sign-ins are stopped after 15 minutes.
- API keys are saved to `<data_dir>/agent-env/<agent>.env` (directory `0700`, file `0600`) and are never logged. They are added to the agent's environment whenever a session for any of its kinds starts. A value set in `[external_agents.agents.<kind>.env]` overrides a saved key.
- An agent counts as signed in when Moltis finds a saved key, a known environment variable (such as `ANTHROPIC_API_KEY` or `GH_TOKEN`), or the CLI's own credential files (such as `~/.claude/.credentials.json` or `~/.codex/auth.json`).

CLI credentials and installed binaries live under the gateway user's `$HOME`. In Docker deployments, mount a persistent volume for that home directory (or set `HOME` to a path on the data volume) so installed agents and sign-ins survive container re-creation.

### RPC methods

All payloads are camelCase JSON.

| Method | Scope | Params | Result |
|--------|-------|--------|--------|
| `external_agents.catalog` | read | `{}` | `{ "agents": [ManagedAgent] }` |
| `external_agents.install` | write | `{ "id": "claude" }` | `{ "ok": true }`, install runs in the background |
| `external_agents.auth.start` | write | `{ "id", "methodId" }` | `ManagedAgent` |
| `external_agents.auth.submit` | write | `{ "id", "code" }` | `ManagedAgent` (code is a pasted code or an API key) |
| `external_agents.auth.cancel` | write | `{ "id" }` | `{ "ok": true }` |

`ManagedAgent` is `{ id, name, kinds, installed, installable, authenticated, membership, version?, loginHint, authMethods: [{ id, name, description?, kind: "oauth" | "device_code" | "api_key" }], install: { state: "idle" | "running" | "failed" | "succeeded", detail? }, auth? }`. `auth` is tagged by `phase`: `{ phase: "in_progress", methodId, url?, userCode?, instructions, expectsCode, codeLabel? }`, `{ phase: "failed", message }`, or `{ phase: "succeeded" }`.

Whenever install or sign-in state changes, the gateway sends an `external_agents.changed` event with payload `{ "agent": ManagedAgent }`. Only clients with the `operator.write` scope receive it. Clients with only `operator.read` get catalog entries with the sign-in link, device code, and CLI text removed.

## Select an ACP agent for a session

The model selector below the chat text field includes installed ACP agents, labeled with the protocol and agent name, such as `ACP: Copilot`. Selecting an ACP entry binds that chat session to the external agent. Select any normal model in the same menu to unbind the ACP agent and return the session to the provider-backed Moltis agent.

Binding is per session. You can bind one chat session to `ACP: Copilot`, another to `ACP: Claude`, and leave other sessions on the normal Moltis agent.

Moltis keeps live external sessions in memory while the gateway process is running. Binding, unbinding, clearing, resetting, deleting, or clearing all sessions shuts down the matching live external process. Persisted external session IDs are stored in session metadata for UI/status visibility and for runtimes that can resume from their own IDs.

## ACP permissions and capabilities

ACP agents can ask Moltis for permission before running tools. Moltis converts ACP permission requests into normal Moltis approval prompts and selects the matching ACP allow or reject option based on the user decision.

Moltis advertises ACP file-system and terminal capabilities to agents. File reads and writes are handled through the ACP client bridge. Terminal requests are supported by the ACP bridge but run inside the Moltis gateway environment, so configure `working_dir` and environment variables deliberately.

## Troubleshooting ACP agents

- If an ACP agent does not appear in the selector, confirm `[external_agents] enabled = true`, restart Moltis, and verify the configured `binary` exists on `$PATH` or is an absolute path.
- If an ACP entry appears as unavailable, run the configured command manually from the same shell or service environment that starts Moltis.
- If the wrong ACP agent is bound, use the selector below the chat text field and choose the desired `ACP: <agent>` entry; choose a normal model to unbind.
- If the agent needs project-local context, set `working_dir` in that agent's config entry.

Current limitations:

- Claude Code persistence uses print-mode `--resume`; it does not yet keep an interactive PTY alive.
- Live external processes are not restored automatically after a Moltis gateway restart.
