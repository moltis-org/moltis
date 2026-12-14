-- Settings hub: full Moltis Web settings parity across Profile, Environment
-- Variables, Memory & QMD, Authentication & API Keys, Remote Access (Tailscale,
-- NetBird, ngrok, Cloudflare), Voice/Phone/Imports, GraphQL/Instrumentation,
-- and Raw `moltis.toml` Config Editor with live validation & daemon restart.

local qr_code = use "qr-code"
local segmented = use "segmented"
local secret_field = use "secret-field"

type State = {
	generation: number?,
	section: string,
	connected: boolean,
	requested_section: string?,
	-- Profile
	agent_name: string,
	agent_emoji: string,
	owner_name: string,
	-- Env vars
	env_vars: { any },
	new_env_key: string,
	new_env_val: string,
	-- Memory
	memory_status: any,
	memory_query: string,
	memory_results: { any },
	-- Security / API keys
	auth_status: any,
	api_keys: { any },
	new_key_label: string,
	created_key: string?,
	-- Remote access
	relay: any,
	relay_request: number,
	relay_pending_action: boolean,
	tailscale: any,
	netbird: any,
	ngrok: any,
	cloudflare: any,
	-- Voice & Imports & System
	tts_status: any,
	stt_status: any,
	graphql_enabled: boolean,
	instrumentation: any,
	import_report: string?,
	-- Raw moltis.toml config
	config_toml: string,
	config_ready: boolean,
	config_dirty: boolean,
	submitted_config: string?,
	config_path: string,
	saving: boolean,
	notice: string?,
	error: string?,
}

local SECTIONS: { { id: string, label: string, icon: string } } = {
	{ id = "profile", label = "Profile", icon = "user" },
	{ id = "env", label = "Environment", icon = "terminal" },
	{ id = "memory", label = "Memory", icon = "database" },
	{ id = "security", label = "Security & Keys", icon = "key" },
	{ id = "remote", label = "Remote Access", icon = "globe" },
	{ id = "voice", label = "Voice & Imports", icon = "mic" },
	{ id = "system", label = "System & GraphQL", icon = "sliders-horizontal" },
	{ id = "config", label = "moltis.toml", icon = "file-code" },
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function http_req(method: string, path: string, body: any, id: string, generation: number?): any
	return { to = "provider:moltis", msg = { expected_generation = generation, http = { method = method, path = path, body = body }, id = id } }
end

local function relay_request(state: State, action: string?, wait: boolean?): any
	state.relay_request += 1
	state.relay_pending_action = action ~= nil
	local body = if action then { action = action, id = state.relay and state.relay.id } else nil
	local path = if wait then "/api/sheprd-relay/status?wait=true" else "/api/sheprd-relay/status"
	return http_req(if action then "POST" else "GET", path, body, "st-relay-" .. tostring(state.relay_request), state.generation)
end

local function relay_card(relay: any): any
	local phase = relay and relay.phase
	local descriptions = {
		unavailable = "This gateway needs the Moltis relay helper.",
		auth_required = "Set up gateway authentication before pairing.",
		off = "Pair a compatible client for encrypted chat outside your tailnet. Tailscale stays unchanged. On iOS 26 or later, scan the QR code with Camera and tap Pair with Mac.",
		starting = "Contacting Sheprd…",
		inviting = "Scan this private invitation within two minutes.",
		confirm = "Approve only if the code matches on both devices.",
		activating = "Waiting for the device to acknowledge pairing…",
		connecting = "Connecting to Sheprd…",
		online = "Listening for your paired device.",
		failed = "Relay connection failed. Check your network and try again.",
		request_error = "Couldn’t check relay status. Refresh to try again.",
		denied = "Sign in as an administrator on the gateway host.",
	}
	local function action(label: string, name: string): any
		return ui.button { label, variant = if name == "approve" or name == "pair" then "primary" else "outline", msg = { relay_action = name } }
	end
	return ui.column {
		class = "page-form",
		gap = "small",
		ui.text { "Sheprd Relay", weight = "semibold" },
		ui.text { descriptions[phase] or "Checking relay…", size = "small", tone = "muted", wrap = true },
		phase == "inviting" and type(relay.invitation) == "string" and qr_code { text = relay.invitation, level = "L", size = 340 },
		phase == "confirm" and ui.text { relay.code or "", size = "large", weight = "semibold" },
		relay and relay.device and ui.text { "Device " .. relay.device, size = "small", wrap = true },
		ui.row {
			gap = "small",
			wrap = true,
			(phase == "off" or (phase == "failed" and not relay.device)) and action("Pair a device", "pair"),
			phase == "confirm" and action("Codes match, approve", "approve"),
			(phase == "starting" or phase == "inviting" or phase == "confirm") and action("Cancel pairing", "cancel"),
			phase == "failed" and relay.device and action("Reconnect", "retry"),
			relay and relay.device and action("Revoke device", "revoke"),
			action("Refresh", "refresh"),
		},
	}
end

local function load_section(state: State): { any }
	if not state.connected then return {} end
	local section = state.section
	state.requested_section = section
	if section == "profile" then
		return { rpc("agent.identity.get", {}, "st-identity") }
	elseif section == "env" then
		return { http_req("GET", "/api/env", nil, "st-env") }
	elseif section == "memory" then
		return { rpc("memory.status", {}, "st-mem") }
	elseif section == "security" then
		return {
			http_req("GET", "/api/auth/status", nil, "st-auth"),
			http_req("GET", "/api/auth/api-keys", nil, "st-keys"),
		}
	elseif section == "remote" then
		return {
			relay_request(state),
			http_req("GET", "/api/tailscale/status", nil, "st-ts"),
			http_req("GET", "/api/netbird/status", nil, "st-nb"),
			http_req("GET", "/api/ngrok/status", nil, "st-ng"),
			http_req("GET", "/api/cloudflare-tunnel/status", nil, "st-cf"),
		}
	elseif section == "voice" then
		return {
			rpc("tts.status", {}, "st-tts"),
			rpc("stt.status", {}, "st-stt"),
		}
	elseif section == "system" then
		return {
			rpc("graphql.config.get", {}, "st-gql"),
			rpc("instrumentation.status", {}, "st-inst"),
		}
	elseif section == "config" then
		return { http_req("GET", "/api/config", nil, "st-cfg") }
	end
	return {}
end

local function initial_state(): State
	return {
		section = "profile",
		connected = false,
		agent_name = "",
		agent_emoji = "",
		owner_name = "",
		env_vars = {},
		new_env_key = "",
		new_env_val = "",
		memory_status = nil,
		memory_query = "",
		memory_results = {},
		auth_status = nil,
		api_keys = {},
		new_key_label = "",
		created_key = nil,
		relay_request = 0,
		relay_pending_action = false,
		tailscale = nil,
		netbird = nil,
		ngrok = nil,
		cloudflare = nil,
		tts_status = nil,
		stt_status = nil,
		graphql_enabled = false,
		instrumentation = nil,
		import_report = nil,
		config_toml = "",
		config_ready = false,
		config_dirty = false,
		config_path = "",
		saving = false,
		notice = nil,
		error = nil,
	}
end

local function appearance(app: any)
	return ui.row {
		class = "page-card", align = "center", gap = "normal",
		ui.text { "Appearance", weight = "semibold" },
		ui.spacer(),
		segmented {
			selected = app.appearance.mode,
			to = "app:appearance",
			options = {
				{ id = "system", label = "System", msg = "system" },
				{ id = "light", label = "Light", msg = "light" },
				{ id = "dark", label = "Dark", msg = "dark" },
			},
		},
	}
end

return mod {
	title = "Settings",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.error = nil
			return state, load_section(state)
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				local section = state.section
				state = initial_state()
				state.section = section
				state.generation = msg.value.generation
			end
			state.connected = msg.value ~= nil and msg.value.connected == true
			if state.connected and state.requested_section ~= state.section then
				return state, load_section(state)
			end
			return state
		elseif type(msg) == "table" and msg.section then
			state.config_ready = false
			state.section = msg.section
			state.relay = nil
			state.notice = nil
			state.error = nil
			return state, load_section(state)
		-- Profile
		elseif type(msg) == "table" and msg.msg == "agent-name" then
			state.agent_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "agent-emoji" then
			state.agent_emoji = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "owner-name" then
			state.owner_name = msg.value or ""
		elseif msg == "save-profile" then
			state.saving = true
			return state, {
				rpc("agents.identity.update", {
					agent_id = "main",
					name = state.agent_name,
					emoji = if state.agent_emoji ~= "" then state.agent_emoji else nil,
					user_name = if state.owner_name ~= "" then state.owner_name else nil,
				}, "st-saved"),
			}
		-- Env vars
		elseif type(msg) == "table" and msg.msg == "env-key" then
			state.new_env_key = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "env-val" then
			state.new_env_val = msg.value or ""
		elseif msg == "add-env" then
			if state.new_env_key == "" then
				state.error = "Variable name is required"
				return state
			end
			return state, { http_req("POST", "/api/env", { key = state.new_env_key, value = state.new_env_val }, "st-env-saved") }
		elseif type(msg) == "table" and msg.delete_env then
			return state, { http_req("DELETE", `/api/env/{msg.delete_env}`, nil, "st-env-saved") }
		-- Memory
		elseif type(msg) == "table" and msg.msg == "mem-query" then
			state.memory_query = msg.value or ""
		elseif msg == "mem-search" or (type(msg) == "table" and msg.msg == "mem-search") then
			if state.memory_query ~= "" then
				return state, { rpc("memory.search", { query = state.memory_query, limit = 10 }, "st-mem-search") }
			end
		-- Security / API keys
		elseif type(msg) == "table" and msg.msg == "key-label" then
			state.new_key_label = msg.value or ""
		elseif msg == "create-key" then
			local label = if state.new_key_label ~= "" then state.new_key_label else "Desktop Key"
			return state, { http_req("POST", "/api/auth/api-keys", { label = label, scopes = { "operator.read", "operator.write", "operator.approvals" } }, "st-key-created") }
		elseif type(msg) == "table" and msg.revoke_key then
			return state, { http_req("DELETE", `/api/auth/api-keys/{msg.revoke_key}`, nil, "st-key-revoked") }
		-- Imports
		elseif type(msg) == "table" and msg.detect_import then
			state.import_report = `Detecting {msg.detect_import}…`
			return state, { rpc(msg.detect_import, {}, "st-import-detect") }
		-- GraphQL
		elseif msg == "toggle-graphql" then
			local next_val = not state.graphql_enabled
			return state, { rpc("graphql.config.set", { enabled = next_val }, "st-gql-saved") }
		-- Raw config
		elseif type(msg) == "table" and msg.msg == "cfg-toml" then
			state.config_toml = msg.value or ""
			state.config_dirty = true
		elseif msg == "validate-cfg" then
			return state, { http_req("POST", "/api/config/validate", { toml = state.config_toml }, "st-cfg-valid", state.generation) }
		elseif msg == "save-cfg" and state.config_ready and not state.saving then
			state.saving = true
			state.submitted_config = state.config_toml
			return state, { http_req("POST", "/api/config", { toml = state.config_toml }, "st-cfg-saved", state.generation) }
		elseif msg == "restart-daemon" then
			return state, { http_req("POST", "/api/restart", nil, "st-saved") }
		-- Replies
		elseif type(msg) == "table" and msg.reply == "st-identity" then
			if msg.ok and type(msg.data) == "table" then
				state.agent_name = msg.data.name or ""
				state.agent_emoji = msg.data.emoji or ""
				state.owner_name = msg.data.user_name or ""
			end
		elseif type(msg) == "table" and msg.reply == "st-env" then
			if msg.ok and type(msg.data) == "table" then
				state.env_vars = msg.data.env_vars or {}
			end
		elseif type(msg) == "table" and msg.reply == "st-env-saved" then
			if msg.ok then
				state.new_env_key = ""
				state.new_env_val = ""
				state.notice = "Environment variables updated"
				return state, { http_req("GET", "/api/env", nil, "st-env") }
			else
				state.error = msg.error or "Failed to update environment variable"
			end
		elseif type(msg) == "table" and msg.reply == "st-mem" then
			if msg.ok then
				state.memory_status = msg.data
			end
		elseif type(msg) == "table" and msg.reply == "st-mem-search" then
			if msg.ok and type(msg.data) == "table" then
				state.memory_results = msg.data.results or msg.data
			else
				state.error = msg.error or "Memory search failed"
			end
		elseif type(msg) == "table" and msg.reply == "st-auth" then
			if msg.ok then
				state.auth_status = msg.data
			end
		elseif type(msg) == "table" and msg.reply == "st-keys" then
			if msg.ok and type(msg.data) == "table" then
				state.api_keys = msg.data.api_keys or {}
			end
		elseif type(msg) == "table" and msg.reply == "st-key-created" then
			if msg.ok and type(msg.data) == "table" then
				state.created_key = msg.data.key
				state.new_key_label = ""
				state.notice = "API key minted (copy it now — shown once)"
				return state, { http_req("GET", "/api/auth/api-keys", nil, "st-keys") }
			else
				state.error = msg.error or "Failed to create API key"
			end
		elseif type(msg) == "table" and msg.reply == "st-key-revoked" then
			if msg.ok then
				state.notice = "API key revoked"
				return state, { http_req("GET", "/api/auth/api-keys", nil, "st-keys") }
			end
		elseif type(msg) == "table" and msg.relay_action and state.connected and state.section == "remote" then
			local action = if msg.relay_action == "refresh" then nil else msg.relay_action
			local request = relay_request(state, action)
			state.relay = nil
			return state, { request }
		elseif type(msg) == "table" and msg.reply == "st-relay-" .. tostring(state.relay_request) and state.section == "remote" then
			if msg.status == 409 and state.connected and state.relay_pending_action then
				-- A newer invitation or phase won the race. Never replay the action.
				state.relay = nil
				return state, { relay_request(state, nil, true) }
			end
			if not msg.ok or type(msg.data) ~= "table" or type(msg.data.phase) ~= "string" then
				state.relay = { phase = if msg.status == 401 or msg.status == 403 then "denied" else "request_error" }
				return state
			end
			state.relay = msg.data
			local phase = msg.data.phase
			if state.connected and (phase == "starting" or phase == "inviting" or phase == "confirm" or phase == "activating" or phase == "connecting") then
				return state, { relay_request(state, nil, true) }
			end
		elseif type(msg) == "table" and msg.reply == "st-ts" then
			if msg.ok then state.tailscale = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-nb" then
			if msg.ok then state.netbird = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-ng" then
			if msg.ok then state.ngrok = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-cf" then
			if msg.ok then state.cloudflare = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-tts" then
			if msg.ok then state.tts_status = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-stt" then
			if msg.ok then state.stt_status = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-import-detect" then
			if msg.ok then
				state.import_report = "Detection succeeded — open source is available for import."
			else
				state.import_report = msg.error or "Not detected on daemon host."
			end
		elseif type(msg) == "table" and msg.reply == "st-gql" then
			if msg.ok and type(msg.data) == "table" then
				state.graphql_enabled = msg.data.enabled == true
			end
		elseif type(msg) == "table" and msg.reply == "st-gql-saved" then
			if msg.ok then
				state.graphql_enabled = not state.graphql_enabled
				state.notice = "GraphQL setting updated"
			end
		elseif type(msg) == "table" and msg.reply == "st-inst" then
			if msg.ok then state.instrumentation = msg.data end
		elseif type(msg) == "table" and msg.reply == "st-cfg" then
			if msg.ok and type(msg.data) == "table" then
				state.config_ready = type(msg.data.toml) == "string"
				if not state.config_dirty then state.config_toml = msg.data.toml or "" end
				state.config_path = msg.data.path or ""
			elseif not msg.ok then
				state.error = msg.error or "Failed to load moltis.toml"
			end
		elseif type(msg) == "table" and msg.reply == "st-cfg-valid" then
			if msg.ok and type(msg.data) == "table" and msg.data.valid then
				state.notice = "Configuration syntax & schema are valid."
				state.error = nil
			else
				state.error = (type(msg.data) == "table" and msg.data.error) or msg.error or "Validation failed"
			end
		elseif type(msg) == "table" and msg.reply == "st-cfg-saved" then
			state.saving = false
			if msg.ok then
				state.config_dirty = state.config_toml ~= state.submitted_config
				state.notice = "Saved moltis.toml. Restart daemon for changes to take effect."
			else
				state.error = msg.error or "Failed to save moltis.toml"
			end
		elseif type(msg) == "table" and msg.reply == "st-saved" then
			state.saving = false
			if msg.ok then
				state.notice = "Saved settings"
			else
				state.error = msg.error or "Failed to save"
			end
		end
	end,

	view = function(state: State, app: any)
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				align = "center",
				justify = "center",
				appearance(app),
				ui.text { "Connect to a Moltis daemon to edit server settings.", tone = "muted" },
			}
		end

		local nav_buttons: { any } = {}
		for _, sec in SECTIONS do
			table.insert(nav_buttons, ui.button {
				sec.label,
				icon = sec.icon :: any,
				small = true,
				variant = if state.section == sec.id then "primary" else "outline",
				msg = { section = sec.id },
			})
		end

		local env_rows: { any } = {}
		for _, v in state.env_vars do
			table.insert(env_rows, ui.row {
				key = tostring(v.id or v.key),
				class = "page-card",
				align = "center",
				gap = "small",
				ui.text { v.key or "", weight = "semibold" },
				ui.text { "••••••••", size = "small", tone = "muted" },
				ui.spacer(),
				v.id and ui.button { icon = "trash-2", small = true, variant = "ghost", msg = { delete_env = v.id } },
			})
		end

		local key_rows: { any } = {}
		for _, k in state.api_keys do
			table.insert(key_rows, ui.row {
				key = tostring(k.id or k.label),
				class = "page-card",
				align = "center",
				gap = "small",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { k.label or "API Key", weight = "semibold" },
					k.key_prefix and ui.text { k.key_prefix .. "…", size = "small", tone = "muted" },
				},
				k.id and ui.button { "Revoke", small = true, variant = "ghost", msg = { revoke_key = k.id } },
			})
		end

		local mem_rows: { any } = {}
		for idx, r in state.memory_results do
			table.insert(mem_rows, ui.column {
				key = tostring(idx),
				class = "page-card",
				gap = "none",
				ui.text { r.path or r.source or "Match", size = "small", weight = "semibold" },
				ui.text { r.text or r.snippet or r.content or "", size = "small", tone = "muted", wrap = true },
			})
		end

		local function tunnel_card(name: string, data: any): any
			local active = type(data) == "table" and (data.running == true or data.connected == true or data.enabled == true)
			return ui.row {
				class = "page-card",
				align = "center",
				gap = "small",
				ui.icon { name = "globe", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.text { name, weight = "semibold" },
					type(data) == "table" and (data.url or data.hostname) and ui.text { data.url or data.hostname, size = "small", tone = "muted" },
				},
				ui.row { class = "tag-pill", state = if active then "success" else nil, ui.text { if active then "Active" else "Inactive", size = "small" } },
			}
		end

		local content: any = nil
		if state.section == "profile" then
			content = ui.column {
				class = "page-form",
				ui.text { "Identity & User Profile", weight = "semibold" },
				ui.row {
					gap = "small",
					ui.input { id = "st-aname", value = state.agent_name, placeholder = "Assistant name (e.g. Moltis)", change = "agent-name", grow = true },
					ui.input { id = "st-aemoji", value = state.agent_emoji, placeholder = "Emoji", change = "agent-emoji", width = 90 },
				},
				ui.input { id = "st-owner", value = state.owner_name, placeholder = "Your name (how the assistant addresses you)", change = "owner-name" },
				ui.row { ui.button { if state.saving then "Saving…" else "Save Profile", icon = "check", variant = "primary", msg = "save-profile" } },
			}
		elseif state.section == "env" then
			content = ui.column {
				gap = "normal",
				ui.column {
					class = "page-form",
					ui.text { "Add Environment Variable", weight = "semibold" },
					ui.row {
						gap = "small",
						ui.input { id = "st-ekey", value = state.new_env_key, placeholder = "KEY_NAME", change = "env-key", width = 220 },
						secret_field { id = "st-eval", value = state.new_env_val, placeholder = "Secret value", change = "env-val" },
						ui.button { "Add", icon = "plus", variant = "primary", msg = "add-env" },
					},
				},
				#env_rows > 0 and ui.column { gap = "small", table.unpack(env_rows) }
					or ui.text { "No custom environment variables stored.", size = "small", tone = "muted" },
			}
		elseif state.section == "memory" then
			content = ui.column {
				gap = "normal",
				ui.row {
					gap = "small",
					ui.input { id = "st-mq", value = state.memory_query, placeholder = "Search agent memory (Enter)…", change = "mem-query", submit = "mem-search", grow = true },
					ui.button { "Search", icon = "search", variant = "primary", msg = "mem-search" },
				},
				#mem_rows > 0 and ui.column { gap = "small", table.unpack(mem_rows) }
					or ui.text { "Enter a query to search indexed MEMORY.md & memory/*.md chunks.", size = "small", tone = "muted" },
			}
		elseif state.section == "security" then
			content = ui.column {
				gap = "normal",
				ui.column {
					class = "page-form",
					ui.text { "Create Scoped API Key", weight = "semibold" },
					ui.row {
						gap = "small",
						ui.input { id = "st-klabel", value = state.new_key_label, placeholder = "Key label (e.g. Laptop Remote)", change = "key-label", grow = true },
						ui.button { "Generate Key", icon = "key", variant = "primary", msg = "create-key" },
					},
					state.created_key and ui.column {
						class = "code-box",
						ui.text { state.created_key, size = "small", wrap = true },
					},
				},
				#key_rows > 0 and ui.column { gap = "small", table.unpack(key_rows) }
					or ui.text { "No API keys minted yet.", size = "small", tone = "muted" },
			}
		elseif state.section == "remote" then
			content = ui.column {
				gap = "small",
				tunnel_card("Tailscale", state.tailscale),
				relay_card(state.relay),
				tunnel_card("NetBird", state.netbird),
				tunnel_card("ngrok", state.ngrok),
				tunnel_card("Cloudflare Tunnel", state.cloudflare),
			}
		elseif state.section == "voice" then
			content = ui.column {
				gap = "normal",
				ui.row {
					class = "page-card",
					align = "center",
					ui.text { "Text-to-Speech (TTS)", weight = "semibold" },
					ui.spacer(),
					ui.text { type(state.tts_status) == "table" and (state.tts_status.provider or "Configured") or "Unavailable", size = "small", tone = "muted" },
				},
				ui.row {
					class = "page-card",
					align = "center",
					ui.text { "Speech-to-Text (STT)", weight = "semibold" },
					ui.spacer(),
					ui.text { type(state.stt_status) == "table" and (state.stt_status.provider or "Configured") or "Unavailable", size = "small", tone = "muted" },
				},
				ui.column {
					class = "page-form",
					ui.text { "Import from Other Assistants", weight = "semibold" },
					ui.row {
						gap = "small",
						wrap = true,
						ui.button { "Detect OpenClaw", small = true, variant = "outline", msg = { detect_import = "openclaw.detect" } },
						ui.button { "Detect Claude", small = true, variant = "outline", msg = { detect_import = "claude.detect" } },
						ui.button { "Detect Codex", small = true, variant = "outline", msg = { detect_import = "codex.detect" } },
						ui.button { "Detect Hermes", small = true, variant = "outline", msg = { detect_import = "hermes.detect" } },
					},
					state.import_report and ui.text { state.import_report, size = "small", tone = "muted" },
				},
			}
		elseif state.section == "system" then
			content = ui.column {
				gap = "normal",
				ui.row {
					class = "page-card",
					align = "center",
					ui.column {
						grow = true,
						gap = "none",
						ui.text { "GraphQL Endpoint", weight = "semibold" },
						ui.text { "Expose /graphql API on the Moltis daemon.", size = "small", tone = "muted" },
					},
					ui.button {
						if state.graphql_enabled then "Enabled" else "Disabled",
						variant = if state.graphql_enabled then "primary" else "outline",
						msg = "toggle-graphql",
					},
				},
				ui.row {
					class = "page-card",
					align = "center",
					ui.column {
						grow = true,
						gap = "none",
						ui.text { "Daemon Process", weight = "semibold" },
						ui.text { "Restart the connected Moltis gateway daemon.", size = "small", tone = "muted" },
					},
					ui.button { "Restart Gateway", icon = "rotate-cw", variant = "outline", msg = "restart-daemon" },
				},
			}
		elseif state.section == "config" then
			content = ui.column {
				gap = "small",
				state.config_path ~= "" and ui.text { state.config_path, size = "small", tone = "muted" },
				ui.input {
					id = "st-cfg-toml",
					value = state.config_toml,
					multiline = true,
					rows = 18,
					max_rows = 30,
					change = "cfg-toml",
				},
				ui.row {
					gap = "small",
					ui.button { "Validate", icon = "check-circle", variant = "outline", msg = "validate-cfg" },
					ui.button { if state.saving then "Saving…" else "Save moltis.toml", icon = "save", variant = "primary", disabled = state.saving or not state.config_ready, msg = "save-cfg" },
					ui.button { "Restart Daemon", icon = "rotate-cw", variant = "outline", msg = "restart-daemon" },
				},
			}
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			ui.row {
				align = "center",
				gap = "small",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { "Settings", size = "title", weight = "semibold" },
					ui.text { "Daemon profile, secrets, memory, security, remote access, voice, and raw moltis.toml.", size = "small", tone = "muted" },
				},
				ui.button { icon = "rotate-cw", variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			appearance(app),
			ui.row { gap = "small", wrap = true, table.unpack(nav_buttons) },
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			content,
		}
	end,
}
