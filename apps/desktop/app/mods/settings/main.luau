-- Settings hub: full Moltis Web settings parity across Appearance & Profile,
-- Environment Variables, Memory & QMD, Authentication & API Keys, Remote Access
-- (Sheprd Relay, Tailscale, NetBird, ngrok, Cloudflare), Voice/Imports,
-- GraphQL/Daemon Control, and Raw `moltis.toml` Config Editor.

local qr_code = use "qr-code"
local segmented = use "segmented"
local secret_field = use "secret-field"
local settings_switch = use "settings-switch"
local status_pill = use "status-pill"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_callout = use "settings-callout"
local settings_empty = use "settings-empty"

local function resolve_skin(override: string?, window: any): string
	if override == "macos" or override == "windows" or override == "linux" then
		return override
	end
	local platform = window and window.platform
	if platform == "windows" then
		return "windows"
	elseif platform == "linux" then
		return "linux"
	end
	return "macos"
end

local function skin_prefix(skin: string): string
	if skin == "windows" then
		return "st-win"
	elseif skin == "linux" then
		return "st-lin"
	end
	return "st-mac"
end

type State = {
	generation: number?,
	section: string,
	skin_override: string,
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

type SectionMeta = {
	id: string,
	label: string,
	icon: string,
	color: string,
	gradient: string,
	title: string,
	description: string,
}

local SECTIONS: { SectionMeta } = {
	{
		id = "profile",
		label = "Profile",
		icon = "user",
		color = "#64748b",
		gradient = "180deg, #7c8ca3, #526074",
		title = "General & Profile",
		description = "Appearance, native platform style, and your assistant's identity and greeting.",
	},
	{
		id = "env",
		label = "Environment",
		icon = "terminal",
		color = "#475569",
		gradient = "180deg, #64748b, #334155",
		title = "Environment Variables",
		description = "Encrypted secrets and custom environment variables injected into tools and providers.",
	},
	{
		id = "memory",
		label = "Memory",
		icon = "database",
		color = "#0ea5e9",
		gradient = "180deg, #38bdf8, #0284c7",
		title = "Memory & QMD Search",
		description = "Query indexed MEMORY.md and memory/*.md chunks stored on your daemon.",
	},
	{
		id = "security",
		label = "Security & Keys",
		icon = "key",
		color = "#e11d48",
		gradient = "180deg, #f43f5e, #be123c",
		title = "Security & API Keys",
		description = "Mint scoped operator API keys for remote clients and revoke unused credentials.",
	},
	{
		id = "remote",
		label = "Remote Access",
		icon = "smartphone",
		color = "#16a34a",
		gradient = "180deg, #22c55e, #15803d",
		title = "Remote Access",
		description = "Pair phones via Sheprd Relay or reach your gateway over Tailscale, NetBird, ngrok, or Cloudflare Tunnel.",
	},
	{
		id = "voice",
		label = "Voice & Imports",
		icon = "mic",
		color = "#9333ea",
		gradient = "180deg, #a855f7, #7e22ce",
		title = "Voice & Assistant Imports",
		description = "Inspect speech synthesis/transcription backends and detect configs from other assistants.",
	},
	{
		id = "system",
		label = "System & GraphQL",
		icon = "sliders-horizontal",
		color = "#6366f1",
		gradient = "180deg, #818cf8, #4f46e5",
		title = "System & GraphQL",
		description = "Toggle gateway API endpoints and manage the connected Moltis daemon lifecycle.",
	},
	{
		id = "config",
		label = "moltis.toml",
		icon = "file-code",
		color = "#334155",
		gradient = "180deg, #475569, #1e293b",
		title = "Configuration (moltis.toml)",
		description = "Edit raw TOML configuration directly with live schema validation.",
	},
}

local function section_meta(id: string): SectionMeta
	for _, s in SECTIONS do
		if s.id == id then
			return s
		end
	end
	return SECTIONS[1]
end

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

local function relay_card(relay: any, skin: string): any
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
		return ui.button {
			label,
			small = true,
			variant = if name == "approve" or name == "pair" then "primary" else "outline",
			msg = { relay_action = name },
		}
	end
	local buttons: { any } = {}
	if phase == "off" or (phase == "failed" and not (relay and relay.device)) then
		table.insert(buttons, action("Pair a device", "pair"))
	end
	if phase == "confirm" then
		table.insert(buttons, action("Codes match, approve", "approve"))
	end
	if phase == "starting" or phase == "inviting" or phase == "confirm" then
		table.insert(buttons, action("Cancel pairing", "cancel"))
	end
	if phase == "failed" and relay and relay.device then
		table.insert(buttons, action("Reconnect", "retry"))
	end
	if relay and relay.device then
		table.insert(buttons, action("Revoke device", "revoke"))
	end
	table.insert(buttons, action("Refresh", "refresh"))

	return settings_callout {
		title = "Sheprd Relay",
		description = descriptions[phase] or "Checking relay…",
		icon = "smartphone",
		tone = if phase == "online" then "success" elseif phase == "failed" or phase == "denied" then "warning" else "accent",
		skin = skin,
		actions = buttons,
		phase == "inviting" and type(relay.invitation) == "string" and qr_code { text = relay.invitation, level = "L", size = 320 },
		phase == "confirm" and ui.text { relay.code or "", size = "large", weight = "semibold" },
		relay and relay.device and ui.text { "Device " .. relay.device, size = "small", tone = "muted", wrap = true },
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
		skin_override = "auto",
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

local function appearance_group(state: State, app: any, skin: string): any
	local skin_override = state.skin_override or "auto"
	return settings_group {
		title = "Appearance & Native Style",
		skin = skin,
		settings_item {
			title = "Theme",
			description = "Match your operating system or lock Moltis Desktop to Light or Dark mode.",
			segmented {
				selected = app.appearance.mode,
				small = true,
				to = "app:appearance",
				options = {
					{ id = "system", label = "System", msg = "system" },
					{ id = "light", label = "Light", msg = "light" },
					{ id = "dark", label = "Dark", msg = "dark" },
				},
			},
		},
		settings_item {
			title = "Window Style",
			description = "Adapts automatically to macOS, Windows 11, or Linux. Pick an OS to preview its native look.",
			segmented {
				selected = skin_override,
				small = true,
				to = "settings-window",
				options = {
					{ id = "auto", label = "Auto", msg = { set_skin = "auto" } },
					{ id = "macos", label = "macOS", msg = { set_skin = "macos" } },
					{ id = "windows", label = "Windows", msg = { set_skin = "windows" } },
					{ id = "linux", label = "Linux", msg = { set_skin = "linux" } },
				},
			},
		},
	}
end

return mod {
	title = "Settings",
	subscribe = { "provider/moltis" },

	styles = {
		[".st-subnav"] = {
			border = true,
			radius = 10,
			padding = 3,
			gap = 2,
		},
		[".st-subtab"] = {
			padding = { 5, 8 },
			gap = 5,
			radius = 7,
			color = "st-muted",
		},
		[".st-subtab-mac:hover"] = { background = "st-mac-hover", color = "st-ink" },
		[".st-subtab-win:hover"] = { background = "st-win-hover", color = "st-ink" },
		[".st-subtab-lin:hover"] = { background = "st-lin-hover", color = "st-ink" },
		[".st-subtab-mac:selected"] = {
			background = "st-mac-card",
			color = "st-ink",
			shadow = "0 1px 2px #00000014",
		},
		[".st-subtab-win:selected"] = {
			background = "st-win-card",
			color = "st-ink",
			shadow = "0 1px 2px #00000014",
		},
		[".st-subtab-lin:selected"] = {
			background = "st-lin-card",
			color = "st-ink",
			shadow = "0 1px 2px #00000014",
		},
	},

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.error = nil
			return state, load_section(state)
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				local section = state.section
				local skin_override = state.skin_override
				state = initial_state()
				state.section = section
				state.skin_override = skin_override
				state.generation = msg.value.generation
			end
			state.connected = msg.value ~= nil and msg.value.connected == true
			if state.connected and state.requested_section ~= state.section then
				return state, load_section(state)
			end
			return state
		elseif type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		elseif type(msg) == "table" and msg.section then
			state.config_ready = false
			state.section = msg.section
			state.relay = nil
			state.notice = nil
			state.error = nil
			local effects = load_section(state)
			if msg.sync then
				table.insert(effects, { to = "settings-window", msg = { sync_location = { page = "settings", section = state.section } } })
			end
			return state, effects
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
		local skin = resolve_skin(state.skin_override, app.window)
		local pfx = skin_prefix(skin)
		local connected = app.moltis and app.moltis.connected == true
		local meta = section_meta(state.section)

		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				scroll = true,
				settings_hero {
					title = "General",
					description = "Appearance, platform chrome, and daemon preferences.",
					icon = "settings",
					color = "#64748b",
					gradient = "180deg, #7c8ca3, #526074",
					skin = skin,
				},
				appearance_group(state, app, skin),
				settings_empty {
					icon = "server",
					skin = skin,
					title = "Not connected to a Moltis daemon",
					description = "Connect to a local or remote Moltis server to edit daemon profile, secrets, memory, and configuration.",
					ui.button {
						"Open Servers & Connection",
						icon = "server",
						small = true,
						variant = "primary",
						to = "settings-window",
						msg = { page = "servers" },
					},
				},
			}
		end

		local subtab_cls = "st-subtab st-subtab-" .. if skin == "windows" then "win" elseif skin == "linux" then "lin" else "mac"
		local subtabs: { any } = {}
		for _, sec in SECTIONS do
			local active = state.section == sec.id
			table.insert(subtabs, ui.row {
				key = "sub_" .. sec.id,
				class = subtab_cls,
				selected = active,
				align = "center",
				shrink = false,
				msg = { section = sec.id, sync = true },
				style = {
					radius = if skin == "windows" then 5 else 7,
				},
				ui.icon { name = sec.icon :: any, size = "small" },
				ui.text { sec.label, style = { font_size = 12 }, weight = if active then "semibold" else "normal" },
			})
		end

		local env_rows: { any } = {}
		for _, v in state.env_vars do
			table.insert(env_rows, settings_item {
				title = v.key or "",
				description = "Stored encrypted in daemon database (••••••••)",
				icon = "terminal",
				v.id and ui.button { icon = "trash-2", small = true, variant = "ghost", tooltip = "Delete variable", msg = { delete_env = v.id } },
			})
		end

		local key_rows: { any } = {}
		for _, k in state.api_keys do
			table.insert(key_rows, settings_item {
				title = k.label or "API Key",
				description = if k.key_prefix then `Prefix: {k.key_prefix}…` else "Scoped operator key",
				icon = "key",
				k.id and ui.button { "Revoke", small = true, variant = "outline", msg = { revoke_key = k.id } },
			})
		end

		local mem_rows: { any } = {}
		for idx, r in state.memory_results do
			table.insert(mem_rows, settings_item {
				title = r.path or r.source or `Match #{idx}`,
				description = r.text or r.snippet or r.content or "",
				icon = "file-text",
			})
		end

		local function tunnel_row(name: string, desc: string, data: any): any
			local active = type(data) == "table" and (data.running == true or data.connected == true or data.enabled == true)
			local host = type(data) == "table" and (data.url or data.hostname)
			return settings_item {
				title = name,
				description = host or desc,
				icon = "globe",
				status_pill {
					label = if active then "Active" else "Inactive",
					tone = if active then "success" else "neutral",
					dot = true,
				},
			}
		end

		local content: any = nil
		if state.section == "profile" then
			content = ui.column {
				gap = "normal",
				appearance_group(state, app, skin),
				settings_group {
					title = "Identity & User Profile",
					skin = skin,
					settings_item {
						title = "Assistant Name & Emoji",
						description = "Shown in chat headers, welcome screens, and notifications.",
						stacked = true,
						ui.input { id = "st-aname", value = state.agent_name, placeholder = "Assistant name (e.g. Moltis)", change = "agent-name", grow = true },
						ui.input { id = "st-aemoji", value = state.agent_emoji, placeholder = "Emoji", change = "agent-emoji", width = 90 },
					},
					settings_item {
						title = "Your Name",
						description = "How the assistant addresses you across sessions.",
						stacked = true,
						ui.input { id = "st-owner", value = state.owner_name, placeholder = "Your name (how the assistant addresses you)", change = "owner-name", grow = true },
					},
					settings_item {
						title = "Apply Profile Changes",
						description = "Updates identity on the connected gateway immediately.",
						ui.button { if state.saving then "Saving…" else "Save Profile", icon = "check", small = true, variant = "primary", msg = "save-profile" },
					},
				},
			}
		elseif state.section == "env" then
			content = ui.column {
				gap = "normal",
				settings_group {
					title = "Add Environment Variable",
					padded = true,
					skin = skin,
					ui.row {
						gap = "small",
						ui.input { id = "st-ekey", value = state.new_env_key, placeholder = "KEY_NAME", change = "env-key", width = 220 },
						secret_field { id = "st-eval", value = state.new_env_val, placeholder = "Secret value", change = "env-val" },
						ui.button { "Add", icon = "plus", variant = "primary", msg = "add-env" },
					},
				},
				#env_rows > 0 and settings_group { title = `Stored Variables ({#env_rows})`, skin = skin, table.unpack(env_rows) }
					or settings_empty {
						icon = "terminal",
						skin = skin,
						title = "No custom environment variables",
						description = "Add API tokens or tool secrets above to make them available to the daemon.",
					},
			}
		elseif state.section == "memory" then
			content = ui.column {
				gap = "normal",
				settings_group {
					title = "Search Indexed Memory",
					padded = true,
					skin = skin,
					ui.row {
						gap = "small",
						ui.input { id = "st-mq", value = state.memory_query, placeholder = "Search agent memory (Enter)…", change = "mem-query", submit = "mem-search", grow = true },
						ui.button { "Search", icon = "search", variant = "primary", msg = "mem-search" },
					},
				},
				#mem_rows > 0 and settings_group { title = `Matches ({#mem_rows})`, skin = skin, table.unpack(mem_rows) }
					or settings_empty {
						icon = "database",
						skin = skin,
						title = "Search indexed MEMORY.md chunks",
						description = "Enter a query above to inspect matching facts and workspace notes.",
					},
			}
		elseif state.section == "security" then
			content = ui.column {
				gap = "normal",
				state.created_key and settings_callout {
					title = "API Key Created — Copy It Now",
					description = "This secret is shown only once. Store it in your password manager or remote client.",
					icon = "key",
					tone = "success",
					skin = skin,
					ui.column {
						class = "code-box",
						ui.text { state.created_key, size = "small", wrap = true },
					},
				},
				settings_group {
					title = "Create Scoped API Key",
					padded = true,
					skin = skin,
					ui.row {
						gap = "small",
						ui.input { id = "st-klabel", value = state.new_key_label, placeholder = "Key label (e.g. Laptop Remote)", change = "key-label", grow = true },
						ui.button { "Generate Key", icon = "key", variant = "primary", msg = "create-key" },
					},
				},
				#key_rows > 0 and settings_group { title = `Active API Keys ({#key_rows})`, skin = skin, table.unpack(key_rows) }
					or settings_empty {
						icon = "key",
						skin = skin,
						title = "No API keys minted yet",
						description = "Generate a scoped key to authenticate CLI clients, mobile apps, or remote desktops.",
					},
			}
		elseif state.section == "remote" then
			content = ui.column {
				gap = "normal",
				relay_card(state.relay, skin),
				settings_group {
					title = "Tunnels & Mesh Networks",
					skin = skin,
					tunnel_row("Tailscale", "Private WireGuard tailnet access.", state.tailscale),
					tunnel_row("NetBird", "Zero-trust peer-to-peer mesh.", state.netbird),
					tunnel_row("ngrok", "Managed public HTTPS ingress.", state.ngrok),
					tunnel_row("Cloudflare Tunnel", "Zero-trust Cloudflare edge tunnel.", state.cloudflare),
				},
			}
		elseif state.section == "voice" then
			content = ui.column {
				gap = "normal",
				settings_group {
					title = "Speech Backends",
					skin = skin,
					settings_item {
						title = "Text-to-Speech (TTS)",
						description = "Synthesize spoken assistant replies.",
						icon = "volume-2",
						status_pill {
							label = if type(state.tts_status) == "table" then (state.tts_status.provider or "Configured") else "Unavailable",
							tone = if type(state.tts_status) == "table" then "success" else "neutral",
						},
					},
					settings_item {
						title = "Speech-to-Text (STT)",
						description = "Transcribe voice messages and dictation.",
						icon = "mic",
						status_pill {
							label = if type(state.stt_status) == "table" then (state.stt_status.provider or "Configured") else "Unavailable",
							tone = if type(state.stt_status) == "table" then "success" else "neutral",
						},
					},
				},
				settings_group {
					title = "Import from Other Assistants",
					padded = true,
					skin = skin,
					ui.text { "Scan the daemon host for existing configurations you can migrate into Moltis.", size = "small", tone = "muted", wrap = true },
					ui.row {
						gap = "small",
						wrap = true,
						ui.button { "Detect OpenClaw", small = true, variant = "outline", msg = { detect_import = "openclaw.detect" } },
						ui.button { "Detect Claude", small = true, variant = "outline", msg = { detect_import = "claude.detect" } },
						ui.button { "Detect Codex", small = true, variant = "outline", msg = { detect_import = "codex.detect" } },
						ui.button { "Detect Hermes", small = true, variant = "outline", msg = { detect_import = "hermes.detect" } },
					},
					state.import_report and ui.text { state.import_report, size = "small", tone = "muted", wrap = true },
				},
			}
		elseif state.section == "system" then
			content = ui.column {
				gap = "normal",
				settings_group {
					title = "Service",
					skin = skin,
					settings_item {
						title = "GraphQL Endpoint",
						description = "Expose /graphql API on the Moltis daemon.",
						settings_switch { on = state.graphql_enabled, skin = skin, msg = "toggle-graphql" },
					},
					settings_item {
						title = "Restart the Daemon",
						description = "Gracefully restart the connected Moltis gateway process.",
						ui.button { "Restart Gateway", icon = "rotate-cw", small = true, variant = "outline", msg = "restart-daemon" },
					},
				},
			}
		elseif state.section == "config" then
			content = settings_group {
				title = "moltis.toml",
				subtitle = if state.config_path ~= "" then state.config_path else nil,
				padded = true,
				skin = skin,
				ui.input {
					id = "st-cfg-toml",
					value = state.config_toml,
					multiline = true,
					mono = true,
					rows = 18,
					max_rows = 30,
					change = "cfg-toml",
				},
				ui.row {
					gap = "small",
					ui.button { "Validate", icon = "check-circle", small = true, variant = "outline", msg = "validate-cfg" },
					ui.button {
						if state.saving then "Saving…" else "Save moltis.toml",
						icon = "save",
						small = true,
						variant = "primary",
						disabled = state.saving or not state.config_ready,
						msg = "save-cfg",
					},
					ui.button { "Restart Daemon", icon = "rotate-cw", small = true, variant = "outline", msg = "restart-daemon" },
				},
			}
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = meta.title,
				description = meta.description,
				icon = meta.icon,
				color = meta.color,
				gradient = meta.gradient,
				skin = skin,
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			ui.row {
				class = "st-subnav",
				wrap = true,
				align = "center",
				shrink = false,
				style = {
					background = pfx .. "-hero",
					border_color = pfx .. "-border",
					radius = if skin == "windows" then 6 else 10,
				},
				table.unpack(subtabs),
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			content,
		}
	end,
}
