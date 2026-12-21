-- Native Settings window: Sheprd-inspired left pane with instant deep search,
-- All/Active filter strip backed by live daemon status, back/forward history
-- across pages/subsections/tabs, and OS-native styling for macOS (System
-- Settings), Windows 11 (Fluent/WinUI 3), and Linux (GNOME/Libadwaita).

local approval_banner = use "approval-banner"
local nav_buttons = use "nav-buttons"
local icon_button = use "icon-button"

type NavItem = {
	id: string,
	label: string,
	icon: string,
	color: string,
	gradient: string,
	keywords: string,
}

type NavGroup = {
	title: string,
	items: { NavItem },
}

type SearchEntry = {
	id: string,
	page: string,
	section: string?,
	tab: string?,
	title: string,
	parent: string,
	icon: string,
	color: string,
	gradient: string,
	keywords: string,
}

type HistoryItem = {
	page: string,
	section: string?,
	tab: string?,
}

type PageStatus = {
	active: boolean,
	badge: string?,
	tone: string?,
}

type State = {
	page: string,
	section: string?,
	tab: string?,
	generation: number?,
	data_epoch: number?,
	connected: boolean,
	window_revision: number,
	skin_override: string, -- "auto" | "macos" | "windows" | "linux"
	query: string,
	focus_search: boolean,
	search_cursor: number,
	filter: string, -- "all" | "active"
	page_status: { [string]: PageStatus },
	probe_floor: { [string]: number },
	probe_seq: number,
	history: { HistoryItem },
	history_idx: number,
}

local GROUPS: { NavGroup } = {
	{
		title = "Core",
		items = {
			{
				id = "settings",
				label = "General",
				icon = "settings",
				color = "#64748b",
				gradient = "180deg, #7c8ca3, #526074",
				keywords = "general preferences appearance theme dark light mode window style macos windows linux profile identity assistant name emoji owner",
			},
			{
				id = "servers",
				label = "Servers & Connection",
				icon = "server",
				color = "#10b981",
				gradient = "180deg, #22c55e, #0f9668",
				keywords = "servers connection local daemon remote https ssh tunnel mdns lan nearby demo workspace digitalocean cloud droplet",
			},
		},
	},
	{
		title = "Workspace",
		items = {
			{
				id = "providers",
				label = "AI Providers",
				icon = "layers",
				color = "#16a34a",
				gradient = "180deg, #22c55e, #15803d",
				keywords = "ai providers models llm openai anthropic claude gemini codex openrouter ollama llama local huggingface api key oauth custom endpoint",
			},
			{
				id = "agents",
				label = "Agents",
				icon = "bot",
				color = "#6366f1",
				gradient = "180deg, #818cf8, #4f46e5",
				keywords = "agents personas soul.md agents.md identity.md tools.md memory.md workspace files presets modes acp external coding agents codex claude copilot sign in",
			},
			{
				id = "projects",
				label = "Projects",
				icon = "folder-git-2",
				color = "#2563eb",
				gradient = "180deg, #3b82f6, #1d4ed8",
				keywords = "projects repositories git worktree branch sandbox image setup teardown context auto-detect",
			},
			{
				id = "skills",
				label = "Skills",
				icon = "sparkles",
				color = "#d97706",
				gradient = "180deg, #f59e0b, #c2610c",
				keywords = "skills bundled categories clawhub git repos security scan quarantine install plugins",
			},
			{
				id = "mcp",
				label = "MCP Servers",
				icon = "plug",
				color = "#0d9488",
				gradient = "180deg, #14b8a6, #0f766e",
				keywords = "mcp model context protocol tools stdio sse http timeout servers",
			},
		},
	},
	{
		title = "Integrations & Automation",
		items = {
			{
				id = "channels",
				label = "Channels",
				icon = "radio",
				color = "#9333ea",
				gradient = "180deg, #a855f7, #7e22ce",
				keywords = "channels messaging telegram discord slack matrix whatsapp signal msteams nostr bots allowlist otp senders",
			},
			{
				id = "connectors",
				label = "Connectors",
				icon = "cable",
				color = "#0284c7",
				gradient = "180deg, #38bdf8, #0369a1",
				keywords = "connectors caldav gmail himalaya email calendar sync datasets accounts",
			},
			{
				id = "crons",
				label = "Crons & Heartbeat",
				icon = "clock",
				color = "#ea580c",
				gradient = "180deg, #fb923c, #c2410c",
				keywords = "crons schedule timer interval heartbeat proactive automation jobs run history",
			},
			{
				id = "webhooks",
				label = "Webhooks",
				icon = "webhook",
				color = "#db2777",
				gradient = "180deg, #f472b6, #be185d",
				keywords = "webhooks inbound http hmac bearer github stripe linear gitlab deliveries payload",
			},
			{
				id = "hooks",
				label = "Hooks",
				icon = "wrench",
				color = "#7c3aed",
				gradient = "180deg, #8b5cf6, #6d28d9",
				keywords = "hooks lifecycle shell scripts events tool calls hook.md reload",
			},
		},
	},
	{
		title = "System & Security",
		items = {
			{
				id = "monitoring",
				label = "Monitoring",
				icon = "activity",
				color = "#0891b2",
				gradient = "180deg, #22d3ee, #0e7490",
				keywords = "monitoring metrics telemetry tokens cost completions sparkline usage stats",
			},
			{
				id = "logs",
				label = "Logs",
				icon = "scroll-text",
				color = "#57534e",
				gradient = "180deg, #78716c, #44403c",
				keywords = "logs tracing error warn info debug trace buffer download diagnostics",
			},
			{
				id = "audit",
				label = "Network Audit",
				icon = "shield-check",
				color = "#e11d48",
				gradient = "180deg, #fb7185, #be123c",
				keywords = "network audit proxy outbound domains allowed denied firewall sandbox security",
			},
			{
				id = "nodes",
				label = "Nodes & Sandboxes",
				icon = "box",
				color = "#4f46e5",
				gradient = "180deg, #6366f1, #3730a3",
				keywords = "nodes companion devices pairing docker apple container sandbox images disk usage cleanup",
			},
		},
	},
}

-- Deep search entries for sub-sections and individual high-value settings
-- buried inside pages so typing "tailscale", "api key", "toml", "graphql",
-- "heartbeat", "models", "containers", etc. jumps straight to the destination.
local DEEP_ENTRIES: { SearchEntry } = {
	{
		id = "settings_profile",
		page = "settings",
		section = "profile",
		title = "Appearance & Profile",
		parent = "General",
		icon = "user",
		color = "#64748b",
		gradient = "180deg, #7c8ca3, #526074",
		keywords = "appearance theme dark light system window style macos windows linux identity assistant name emoji owner",
	},
	{
		id = "settings_env",
		page = "settings",
		section = "env",
		title = "Environment Variables",
		parent = "General",
		icon = "terminal",
		color = "#475569",
		gradient = "180deg, #64748b, #334155",
		keywords = "environment variables secrets env keys tokens",
	},
	{
		id = "settings_memory",
		page = "settings",
		section = "memory",
		title = "Memory & QMD Search",
		parent = "General",
		icon = "database",
		color = "#0ea5e9",
		gradient = "180deg, #38bdf8, #0284c7",
		keywords = "memory qmd embeddings search memory.md chunks index",
	},
	{
		id = "settings_security",
		page = "settings",
		section = "security",
		title = "Security & API Keys",
		parent = "General",
		icon = "key",
		color = "#e11d48",
		gradient = "180deg, #f43f5e, #be123c",
		keywords = "security authentication password passkey api keys mint generate revoke scopes",
	},
	{
		id = "settings_remote",
		page = "settings",
		section = "remote",
		title = "Remote Access & Sheprd Relay",
		parent = "General",
		icon = "smartphone",
		color = "#16a34a",
		gradient = "180deg, #22c55e, #15803d",
		keywords = "remote access sheprd relay pair device iphone qr code tailscale netbird ngrok cloudflare tunnel",
	},
	{
		id = "settings_voice",
		page = "settings",
		section = "voice",
		title = "Voice, TTS/STT & Imports",
		parent = "General",
		icon = "mic",
		color = "#9333ea",
		gradient = "180deg, #a855f7, #7e22ce",
		keywords = "voice speech tts text to speech stt whisper audio import openclaw claude codex hermes",
	},
	{
		id = "settings_system",
		page = "settings",
		section = "system",
		title = "GraphQL & Daemon Control",
		parent = "General",
		icon = "sliders-horizontal",
		color = "#6366f1",
		gradient = "180deg, #818cf8, #4f46e5",
		keywords = "system graphql endpoint api instrumentation restart daemon gateway",
	},
	{
		id = "settings_config",
		page = "settings",
		section = "config",
		title = "Raw moltis.toml Config",
		parent = "General",
		icon = "file-code",
		color = "#334155",
		gradient = "180deg, #475569, #1e293b",
		keywords = "config moltis.toml toml raw editor validate schema configuration",
	},
	{
		id = "providers_models",
		page = "providers",
		tab = "models",
		title = "Model Catalog",
		parent = "AI Providers",
		icon = "layers",
		color = "#16a34a",
		gradient = "180deg, #22c55e, #15803d",
		keywords = "models catalog enable disable test reasoning vision tools detect",
	},
	{
		id = "providers_local",
		page = "providers",
		tab = "local",
		title = "Local Models (llama.cpp / HF)",
		parent = "AI Providers",
		icon = "layers",
		color = "#16a34a",
		gradient = "180deg, #22c55e, #15803d",
		keywords = "local models llama.cpp gguf huggingface download offline",
	},
	{
		id = "agents_files",
		page = "agents",
		tab = "files",
		title = "Agent Workspace Files (SOUL.md)",
		parent = "Agents",
		icon = "bot",
		color = "#6366f1",
		gradient = "180deg, #818cf8, #4f46e5",
		keywords = "soul.md agents.md identity.md tools.md prompt markdown editor",
	},
	{
		id = "agents_coding",
		page = "agents",
		tab = "coding",
		title = "Coding Agents (ACP)",
		parent = "Agents",
		icon = "bot",
		color = "#6366f1",
		gradient = "180deg, #818cf8, #4f46e5",
		keywords = "coding agents acp codex claude code antigravity copilot gemini kimi muse opencode install sign in login membership chatgpt plus pro max device code api key",
	},
	{
		id = "crons_heartbeat",
		page = "crons",
		tab = "heartbeat",
		title = "Proactive Heartbeat Loop",
		parent = "Crons & Heartbeat",
		icon = "clock",
		color = "#ea580c",
		gradient = "180deg, #fb923c, #c2410c",
		keywords = "heartbeat proactive check interval prompt",
	},
	{
		id = "nodes_containers",
		page = "nodes",
		tab = "containers",
		title = "Sandbox Containers",
		parent = "Nodes & Sandboxes",
		icon = "box",
		color = "#4f46e5",
		gradient = "180deg, #6366f1, #3730a3",
		keywords = "docker apple container sandbox running stop remove cleanup",
	},
	{
		id = "nodes_images",
		page = "nodes",
		tab = "images",
		title = "Sandbox Images & Disk Usage",
		parent = "Nodes & Sandboxes",
		icon = "box",
		color = "#4f46e5",
		gradient = "180deg, #6366f1, #3730a3",
		keywords = "sandbox images cached prune disk usage docker",
	},
}

local ITEM_BY_ID: { [string]: NavItem } = {}
for _, group in GROUPS do
	for _, item in group.items do
		ITEM_BY_ID[item.id] = item
	end
end

local function effective_skin(state: State, window: any): string
	if state.skin_override == "macos" or state.skin_override == "windows" or state.skin_override == "linux" then
		return state.skin_override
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

local function search_hits(query: string): { SearchEntry }
	local q = string.lower(string.match(query, "^%s*(.-)%s*$") or "")
	if q == "" then
		return {}
	end
	local tokens: { string } = {}
	for tok in string.gmatch(q, "%S+") do
		table.insert(tokens, tok)
	end
	local function matches(haystack: string): boolean
		local lower = string.lower(haystack)
		for _, tok in tokens do
			if string.find(lower, tok, 1, true) == nil then
				return false
			end
		end
		return true
	end

	local title_hits: { SearchEntry } = {}
	local keyword_hits: { SearchEntry } = {}
	local function add_if_match(entry: SearchEntry, parent_text: string)
		local lower_title = string.lower(entry.title)
		if string.find(lower_title, q, 1, true) ~= nil then
			table.insert(title_hits, entry)
		elseif matches(entry.title .. " " .. parent_text .. " " .. entry.keywords) then
			table.insert(keyword_hits, entry)
		end
	end

	for _, group in GROUPS do
		for _, item in group.items do
			add_if_match({
				id = item.id,
				page = item.id,
				title = item.label,
				parent = group.title,
				icon = item.icon,
				color = item.color,
				gradient = item.gradient,
				keywords = item.keywords,
			}, group.title)
		end
	end
	for _, entry in DEEP_ENTRIES do
		add_if_match(entry, entry.parent)
	end

	local out: { SearchEntry } = {}
	for _, hit in title_hits do
		table.insert(out, hit)
	end
	for _, hit in keyword_hits do
		table.insert(out, hit)
	end
	return out
end

local function list_count(data: any, field: string?): number
	if type(data) ~= "table" then
		return 0
	end
	local list = if field and type(data[field]) == "table" then data[field] else data
	if type(list) ~= "table" then
		return 0
	end
	return #list
end

local function enabled_count(data: any, field: string?): number
	if type(data) ~= "table" then
		return 0
	end
	local list = if field and type(data[field]) == "table" then data[field] else data
	if type(list) ~= "table" then
		return 0
	end
	local on = 0
	for _, entry in list do
		if type(entry) == "table" and entry.enabled ~= false then
			on += 1
		end
	end
	return on
end

local function probe_active_pages(state: State): { any }
	if not state.connected or state.generation == nil then
		return {}
	end
	state.probe_seq += 1
	local gen = state.generation
	local epoch = state.data_epoch
	local seq = state.probe_seq
	local function rpc_probe(method: string, name: string): any
		return {
			to = "provider:moltis",
			msg = {
				rpc = method,
				params = {},
				expected_generation = gen,
				id = { probe = name, generation = gen, data_epoch = epoch, seq = seq },
			},
		}
	end
	local function http_probe(path: string, name: string): any
		return {
			to = "provider:moltis",
			msg = {
				http = { method = "GET", path = path },
				expected_generation = gen,
				id = { probe = name, generation = gen, data_epoch = epoch, seq = seq },
			},
		}
	end
	return {
		rpc_probe("agents.list", "agents"),
		rpc_probe("projects.list", "projects"),
		http_probe("/api/skills", "skills"),
		rpc_probe("mcp.list", "mcp"),
		rpc_probe("channels.status", "channels"),
		rpc_probe("connectors.accounts.list", "connectors"),
		rpc_probe("cron.list", "crons"),
		rpc_probe("webhooks.list", "webhooks"),
		rpc_probe("hooks.list", "hooks"),
		rpc_probe("node.list", "nodes"),
	}
end

local function apply_probe_reply(state: State, probe: string, data: any)
	if probe == "agents" then
		local n = list_count(data, "agents")
		state.page_status.agents = { active = n > 0, badge = if n > 0 then tostring(n) else nil, tone = "muted" }
	elseif probe == "projects" then
		local n = list_count(data, "projects")
		state.page_status.projects = { active = n > 0, badge = if n > 0 then tostring(n) else nil, tone = "muted" }
	elseif probe == "skills" then
		local on = enabled_count(data, "skills")
		state.page_status.skills = { active = on > 0, badge = if on > 0 then `{on} on` else nil, tone = "muted" }
	elseif probe == "mcp" then
		local on = enabled_count(data, "servers")
		state.page_status.mcp = { active = on > 0, badge = if on > 0 then `{on} on` else nil, tone = "muted" }
	elseif probe == "channels" then
		local n = list_count(data, "channels")
		state.page_status.channels = { active = n > 0, badge = if n > 0 then `{n} on` else nil, tone = if n > 0 then "live" else "muted" }
	elseif probe == "connectors" then
		local n = list_count(data, "accounts")
		state.page_status.connectors = { active = n > 0, badge = if n > 0 then tostring(n) else nil, tone = "muted" }
	elseif probe == "crons" then
		local on = enabled_count(data, "jobs")
		state.page_status.crons = { active = on > 0, badge = if on > 0 then `{on} on` else nil, tone = "muted" }
	elseif probe == "webhooks" then
		local on = enabled_count(data, "webhooks")
		state.page_status.webhooks = { active = on > 0, badge = if on > 0 then `{on} on` else nil, tone = "muted" }
	elseif probe == "hooks" then
		local on = enabled_count(data, "hooks")
		state.page_status.hooks = { active = on > 0, badge = if on > 0 then `{on} on` else nil, tone = "muted" }
	elseif probe == "nodes" then
		local n = list_count(data, "nodes")
		state.page_status.nodes = { active = n > 0, badge = if n > 0 then tostring(n) else nil, tone = if n > 0 then "live" else "muted" }
	end
end

local function live_badge(state: State, id: string, m: any): (string?, string?)
	local reported = state.page_status[id]
	if reported and reported.badge then
		return reported.badge, reported.tone
	end
	if not m then
		return nil, nil
	end
	if id == "servers" then
		if m.demo then
			return "Demo", "accent"
		elseif m.connected then
			local srv = m.active_server
			if srv and srv.is_local then
				return "Local", "live"
			end
			return "Live", "live"
		else
			return "Offline", "warning"
		end
	elseif id == "providers" then
		local models = m.models
		if type(models) == "table" and #models > 0 then
			return `{#models} on`, "muted"
		elseif m.connected then
			return "Setup", "warning"
		end
	elseif id == "monitoring" then
		local sessions = m.sessions
		if m.connected and type(sessions) == "table" and #sessions > 0 then
			return "Live", "live"
		end
	elseif id == "audit" then
		local approvals = m.approvals_count or 0
		if approvals > 0 then
			return tostring(approvals), "warning"
		end
	end
	return nil, nil
end

-- Returns true if confirmed active, false if confirmed inactive, or nil if
-- this page's daemon state has not been loaded/probed yet (so active features
-- are never hidden before their status is known).
local function item_active_state(state: State, id: string, m: any): boolean?
	if id == "settings" or id == "servers" then
		return true
	end
	if id == "providers" then
		if m and type(m.models) == "table" and #m.models > 0 then
			return true
		end
		local rep = state.page_status.providers
		if rep ~= nil then
			return rep.active
		end
		return false
	end
	if id == "monitoring" or id == "logs" then
		return m ~= nil and m.connected == true
	end
	if id == "audit" then
		if m and (m.approvals_count or 0) > 0 then
			return true
		end
		local rep = state.page_status.audit
		if rep ~= nil then
			return rep.active
		end
		return m ~= nil and m.connected == true
	end
	local rep = state.page_status[id]
	if rep ~= nil then
		return rep.active
	end
	return nil
end

local function push_history(state: State, page: string, section: string?, tab: string?)
	local cur = state.history[state.history_idx]
	if cur and cur.page == page and cur.section == section and cur.tab == tab then
		return
	end
	while #state.history > state.history_idx do
		table.remove(state.history)
	end
	table.insert(state.history, { page = page, section = section, tab = tab })
	if #state.history > 40 then
		table.remove(state.history, 1)
	end
	state.history_idx = #state.history
end

local function send_tab_effect(page: string, tab: string): any
	if page == "providers" then
		return { to = "providers", msg = { navigate_tab = tab } }
	end
	return { to = page, msg = { tab = tab } }
end

local function navigate_to(
	state: State,
	page: string,
	section: string?,
	tab: string?,
	create: boolean?,
	record_history: boolean?
): { any }
	local effects: { any } = {}
	if state.page ~= page and (state.page == "channels" or state.page == "servers") then
		table.insert(effects, { to = state.page, msg = "leave-workspace" })
	end
	state.page = page
	state.section = section
	state.tab = tab
	if record_history ~= false then
		push_history(state, page, section, tab)
	end
	table.insert(effects, { to = page, msg = { skin_override = state.skin_override } })
	if page ~= "servers" then
		if section then
			table.insert(effects, { to = page, msg = { section = section } })
		else
			table.insert(effects, { to = page, msg = "load" })
		end
		if tab then
			table.insert(effects, send_tab_effect(page, tab))
		end
		if page == "projects" and create then
			table.insert(effects, { to = page, msg = "new-project" })
		end
	end
	return effects
end

return mod {
	title = "Settings",
	subscribe = { "app/window", "provider/moltis" },
	window = {
		titlebar = "hidden",
		traffic_lights = { x = 14, y = 14 },
		size = { width = 1140, height = 780 },
		min_size = { width = 820, height = 500 },
	},

	styles = {
		[".sw-search-mac"] = {
			background = "st-mac-search",
			border = true,
			border_color = "st-mac-border",
			radius = 8,
			padding = { 3, 9 },
			gap = 7,
		},
		[".sw-search-win"] = {
			background = "st-win-search",
			border = true,
			border_color = "st-win-border",
			radius = 5,
			padding = { 4, 10 },
			gap = 8,
		},
		[".sw-search-lin"] = {
			background = "st-lin-search",
			border = true,
			border_color = "st-lin-border",
			radius = 8,
			padding = { 3, 9 },
			gap = 7,
		},
		[".sw-search-input"] = {
			background = "#00000000",
			border = "none",
			shadow = "none",
			padding = { 2, 0 },
			font_size = 12.5,
		},
		[".sw-filter-tab"] = {
			padding = { 4, 2, 5, 2 },
			gap = 5,
			border = "bottom",
			border_color = "#00000000",
		},
		[".sw-filter-tab:selected"] = {
			border = "bottom",
			border_color = "st-ink",
		},
		[".sw-filter-count"] = {
			background = "muted",
			radius = 999,
			padding = { 0, 6 },
		},
		-- macOS nav row
		[".sw-row-mac"] = { padding = { 5, 9 }, gap = 10, radius = 9 },
		[".sw-row-mac:hover"] = { background = "st-mac-hover" },
		[".sw-row-mac:selected"] = { background = "st-mac-active" },
		-- Windows 11 Fluent nav row
		[".sw-row-win"] = { padding = { 6, 10, 6, 6 }, gap = 9, radius = 5 },
		[".sw-row-win:hover"] = { background = "st-win-hover" },
		[".sw-row-win:selected"] = { background = "st-win-active" },
		-- Linux Adwaita nav row
		[".sw-row-lin"] = { padding = { 6, 10 }, gap = 10, radius = 8 },
		[".sw-row-lin:hover"] = { background = "st-lin-hover" },
		[".sw-row-lin:selected"] = { background = "st-lin-active" },
		[".sw-tile"] = { radius = 6 },
		[".sw-win-pill"] = { radius = 2, background = "st-win-accent" },
		[".sw-section-heading"] = {
			font_size = 11.5,
			weight = "semibold",
			color = "st-muted",
			padding = { 10, 10, 3, 10 },
		},
		[".sw-header-title"] = { font_size = 14.5, weight = "semibold", color = "st-ink" },
		[".sw-close:hover"] = { background = "danger", color = "#ffffff" },
	},

	init = function(): State
		return {
			page = "settings",
			section = "profile",
			tab = nil,
			generation = nil,
			data_epoch = nil,
			connected = false,
			window_revision = 0,
			skin_override = "auto",
			query = "",
			focus_search = false,
			search_cursor = 1,
			filter = "all",
			page_status = {},
			probe_floor = {},
			probe_seq = 0,
			history = { { page = "settings", section = "profile" } },
			history_idx = 1,
		}
	end,

	update = function(state: State, msg: any)
		if msg == "focus-search" then
			state.focus_search = true
			return state
		elseif msg == "clear-search" then
			state.query = ""
			state.focus_search = false
			state.search_cursor = 1
			return state
		elseif msg == "search-up" then
			local hits = search_hits(state.query)
			if #hits > 0 then
				state.search_cursor = if state.search_cursor <= 1 then #hits else state.search_cursor - 1
			end
			return state
		elseif msg == "search-down" then
			local hits = search_hits(state.query)
			if #hits > 0 then
				state.search_cursor = if state.search_cursor >= #hits then 1 else state.search_cursor + 1
			end
			return state
		elseif msg == "search-open" then
			local hits = search_hits(state.query)
			local pick = hits[state.search_cursor] or hits[1]
			if pick then
				state.focus_search = false
				return state, navigate_to(state, pick.page, pick.section, pick.tab, nil, true)
			end
			return state
		elseif msg == "nav-back" then
			if state.history_idx > 1 then
				state.history_idx -= 1
				local target = state.history[state.history_idx]
				return state, navigate_to(state, target.page, target.section, target.tab, nil, false)
			end
			return state
		elseif msg == "nav-forward" then
			if state.history_idx < #state.history then
				state.history_idx += 1
				local target = state.history[state.history_idx]
				return state, navigate_to(state, target.page, target.section, target.tab, nil, false)
			end
			return state
		elseif msg == "reload-current" then
			local effects: { any } = {}
			if state.page ~= "servers" then
				table.insert(effects, { to = state.page, msg = "load" })
			end
			if state.filter == "active" then
				for _, eff in probe_active_pages(state) do
					table.insert(effects, eff)
				end
			end
			if #effects > 0 then
				return state, effects
			end
			return state
		end

		if type(msg) ~= "table" then
			return
		end
		if msg.topic == "app/window" then
			state.window_revision += 1
			return state
		end
		if msg.topic == "provider/moltis" then
			local m = msg.value
			local gen = m and m.generation
			local epoch = m and m.data_epoch
			local conn = m ~= nil and m.connected == true
			local changed = gen ~= state.generation or epoch ~= state.data_epoch
			local became_connected = conn and not state.connected
			if changed then
				state.generation = gen
				state.data_epoch = epoch
				state.page_status = {}
				state.probe_floor = {}
				state.probe_seq += 1
			elseif not conn and state.connected then
				state.probe_seq += 1
			end
			state.connected = conn
			if conn and state.filter == "active" and (changed or became_connected) then
				return state, probe_active_pages(state)
			end
			return state
		end
		if type(msg.reply) == "table" and type(msg.reply.probe) == "string" then
			if
				msg.reply.generation ~= state.generation
				or msg.reply.data_epoch ~= state.data_epoch
				or msg.reply.seq ~= state.probe_seq
				or msg.reply.seq <= (state.probe_floor[msg.reply.probe] or 0)
			then
				return state
			end
			if msg.ok then
				apply_probe_reply(state, msg.reply.probe, msg.data)
			end
			return state
		end
		if type(msg.page_status) == "table" and type(msg.page_status.page) == "string" and ITEM_BY_ID[msg.page_status.page] then
			local ps = msg.page_status
			local valid_gen = ps.generation == nil or ps.generation == state.generation
			local valid_epoch = ps.data_epoch == nil or ps.data_epoch == state.data_epoch
			if valid_gen and valid_epoch then
				state.page_status[ps.page] = {
					active = ps.active == true,
					badge = if type(ps.badge) == "string" then ps.badge else nil,
					tone = if ps.tone == "live" or ps.tone == "muted" or ps.tone == "accent" or ps.tone == "warning"
						then ps.tone
						else "muted",
				}
				state.probe_floor[ps.page] = state.probe_seq
			end
			return state
		end
		if type(msg.sync_location) == "table" and type(msg.sync_location.page) == "string" then
			local loc = msg.sync_location
			if loc.page == state.page then
				state.section = loc.section
				state.tab = loc.tab
				push_history(state, loc.page, loc.section, loc.tab)
			end
			return state
		end
		if msg.msg == "search-query" then
			state.query = msg.value or ""
			state.focus_search = false
			state.search_cursor = 1
			return state
		end
		if msg.msg == "search-open" then
			local hits = search_hits(state.query)
			local pick = hits[state.search_cursor] or hits[1]
			if pick then
				state.focus_search = false
				return state, navigate_to(state, pick.page, pick.section, pick.tab, nil, true)
			end
			return state
		end
		if msg.set_filter == "all" or msg.set_filter == "active" then
			state.filter = msg.set_filter
			if state.filter == "active" then
				return state, probe_active_pages(state)
			end
			return state
		end
		if msg.set_skin == "auto" or msg.set_skin == "macos" or msg.set_skin == "windows" or msg.set_skin == "linux" then
			state.skin_override = msg.set_skin
			local effects: { any } = { { to = state.page, msg = { skin_override = state.skin_override } } }
			if state.page ~= "settings" then
				table.insert(effects, { to = "settings", msg = { skin_override = state.skin_override } })
			end
			return state, effects
		end
		-- Focus and size changes reach the page before its props update.
		-- Opening or closing a mod window rehomes the page after redraw,
		-- so only a change of window context reports the new revision.
		if msg.page_window == state.window_revision and (state.page == "channels" or state.page == "servers") then
			return state, { { to = state.page, msg = "leave-workspace" } }
		end
		if msg.review_session then
			return state, {
				{ to = "provider:moltis", msg = { select_session = msg.review_session, expected_generation = msg.generation } },
				{ to = "shell", msg = { page = "chat" } },
			}
		end

		local requested_section = if msg.page == "remote" then "remote" else msg.section
		local page = if msg.page == "remote" then "settings" else msg.page
		if type(page) == "string" and ITEM_BY_ID[page] then
			if msg.clear_search then
				state.query = ""
				state.focus_search = false
			end
			return state, navigate_to(state, page, requested_section, msg.tab, msg.create, true)
		end
	end,

	view = function(state: State, app: any)
		local m = app.moltis
		local window = app.window or {}
		local skin = effective_skin(state, window)
		local pfx = skin_prefix(skin)
		local is_mac = skin == "macos"
		local is_win = skin == "windows"
		local is_lin = skin == "linux"
		local real_mac = window.platform == "macos" or window.platform == nil
		local hidden_tb = window.titlebar == "hidden" or window.titlebar == nil
		local mac_traffic_space = real_mac and hidden_tb and not window.fullscreen
		local show_window_btns = hidden_tb and ((not real_mac) or (not is_mac))

		local approvals = (m and m.approvals) or {}
		local first_approval = approvals[1]

		local active_count = 0
		for _, group in GROUPS do
			for _, item in group.items do
				if item_active_state(state, item.id, m) == true then
					active_count += 1
				end
			end
		end

		local query_trimmed = string.match(state.query, "^%s*(.-)%s*$") or ""
		local searching = query_trimmed ~= ""
		local row_class = if is_win then "sw-row-win" elseif is_lin then "sw-row-lin" else "sw-row-mac"
		local search_class = if is_win then "sw-search-win" elseif is_lin then "sw-search-lin" else "sw-search-mac"

		local function nav_glyph(icon_name: string, color: string, gradient: string, selected: boolean): any
			if is_mac then
				return ui.row {
					class = "sw-tile",
					width = 22,
					height = 22,
					shrink = false,
					align = "center",
					justify = "center",
					style = { background = color, gradient = gradient },
					ui.icon { name = icon_name :: any, style = { font_size = 12.5, color = "#ffffff" } },
				}
			end
			local glyph_color = if is_win and selected then "st-win-accent" elseif selected then "st-ink" else "st-muted"
			return ui.icon { name = icon_name :: any, style = { font_size = 15, color = glyph_color } }
		end

		local nav_rows: { any } = {}
		if searching then
			local hits = search_hits(state.query)
			if #hits == 0 then
				table.insert(nav_rows, ui.column {
					align = "center",
					style = { padding = { 28, 12 }, gap = 6 },
					ui.icon { name = "search", style = { font_size = 18, color = "st-muted" } },
					ui.text { "No matching settings", size = "small", weight = "medium", tone = "muted" },
					ui.text { `Try "providers", "tailscale", or "toml".`, size = "small", tone = "muted", wrap = true },
				})
			else
				table.insert(nav_rows, ui.text {
					`{#hits} {if #hits == 1 then "result" else "results"}`,
					class = "sw-section-heading",
				})
				for idx, hit in hits do
					local focused = idx == state.search_cursor
					local key_id = string.gsub("hit_" .. hit.id, "[^%w_%-]", "_")
					table.insert(nav_rows, ui.row {
						key = key_id,
						class = row_class,
						selected = focused,
						align = "center",
						shrink = false,
						msg = { page = hit.page, section = hit.section, tab = hit.tab },
						is_win and ui.row {
							width = 3,
							height = 16,
							shrink = false,
							class = if focused then "sw-win-pill" else nil,
						},
						nav_glyph(hit.icon, hit.color, hit.gradient, focused),
						ui.column {
							grow = true,
							style = { gap = 1 },
							ui.text {
								hit.title,
								style = { font_size = 13, color = "st-ink" },
								weight = if focused then "semibold" else "medium",
								truncate = true,
							},
							ui.text { hit.parent, style = { font_size = 11, color = "st-muted" }, truncate = true },
						},
					})
				end
			end
		else
			local visible_groups = 0
			for g_idx, group in GROUPS do
				local items_to_show: { NavItem } = {}
				for _, item in group.items do
					local active_state = item_active_state(state, item.id, m)
					if state.filter == "all" or active_state ~= false or item.id == state.page then
						table.insert(items_to_show, item)
					end
				end
				if #items_to_show > 0 then
					visible_groups += 1
					if is_win then
						table.insert(nav_rows, ui.text { group.title, class = "sw-section-heading" })
					elseif visible_groups > 1 then
						table.insert(nav_rows, ui.row {
							key = "div_" .. tostring(g_idx),
							height = 1,
							shrink = false,
							style = {
								background = pfx .. "-divider",
								margin = { 7, 10 },
							},
						})
					end
					for _, item in items_to_show do
						local selected = item.id == state.page
						local badge_text, badge_tone = live_badge(state, item.id, m)
						local badge_color = if badge_tone == "live"
							then (if is_mac and selected then "st-mac-active-ink" else "st-live")
							elseif badge_tone == "warning" then "warning"
							elseif badge_tone == "accent" then "accent"
							else "st-muted"
						table.insert(nav_rows, ui.row {
							key = item.id,
							class = row_class,
							selected = selected,
							align = "center",
							shrink = false,
							msg = { page = item.id },
							is_win and ui.row {
								width = 3,
								height = 16,
								shrink = false,
								class = if selected then "sw-win-pill" else nil,
							},
							nav_glyph(item.icon, item.color, item.gradient, selected),
							ui.column {
								grow = true,
								gap = "none",
								ui.text {
									item.label,
									truncate = true,
									style = { font_size = 13, color = "st-ink" },
									weight = if selected then "semibold" else "normal",
								},
							},
							badge_text and ui.text {
								badge_text,
								style = { font_size = 11.5, color = badge_color },
								weight = if badge_tone == "live" or badge_tone == "warning" then "medium" else "normal",
							},
						})
					end
				end
			end
		end

		local current_item = ITEM_BY_ID[state.page]
		local current_title = if current_item then current_item.label else "Settings"
		local connected = m and m.connected == true
		local phase_kind = m and m.phase and m.phase.kind or "connecting"
		local dot_state = if connected
			then "connected"
			elseif phase_kind == "connecting" or phase_kind == "reconnecting" then "connecting"
			else "offline"
		local srv_name = m and m.active_server and m.active_server.name or nil
		local version = m and m.daemon_version
		local footer_status = if connected
			then (if m and m.demo then "Demo Mode · In-memory preview" elseif srv_name then `Connected · {srv_name}` else "Connected")
			elseif phase_kind == "connecting" then "Connecting to daemon…"
			elseif phase_kind == "reconnecting" then "Reconnecting…"
			else "Not connected"

		local shortcut_hint = if real_mac then "⌘F" else "Ctrl+F"

		local left_pane = ui.column {
			width = if is_win then 262 else 258,
			shrink = false,
			gap = "none",
			style = {
				background = pfx .. "-sidebar",
				border = "right",
				border_color = pfx .. "-border",
			},
			-- Top drag zone / traffic light room
			mac_traffic_space and ui.row { height = 40, shrink = false, drag = true }
				or ui.row {
					height = if is_win then 44 else 14,
					shrink = false,
					drag = true,
					align = "center",
					style = { padding = { 0, 14 } },
					is_win and ui.text { "Settings", style = { font_size = 13.5, weight = "semibold", color = "st-ink" } },
				},
			-- Pinned search box
			ui.column {
				shrink = false,
				style = { padding = { 2, 12, 8, 12 }, gap = 8 },
				ui.row {
					class = search_class,
					align = "center",
					ui.icon { name = "search", style = { font_size = 13.5, color = "st-muted" } },
					ui.input {
						id = "settings-search",
						value = state.query,
						placeholder = "Search settings",
						change = "search-query",
						submit = "search-open",
						keys = {
							escape = "clear-search",
							up = "search-up",
							down = "search-down",
						},
						focus = state.focus_search,
						grow = true,
						class = "sw-search-input",
					},
					if searching
						then ui.row {
							align = "center",
							justify = "center",
							width = 18,
							height = 18,
							msg = "clear-search",
							tooltip = "Clear search (Esc)",
							ui.icon { name = "x", style = { font_size = 12, color = "st-muted" } },
						}
						else ui.text { shortcut_hint, style = { font_size = 11, color = "st-muted" } },
				},
				-- Sheprd-inspired All | Active filter tabs
				not searching and ui.row {
					align = "center",
					style = { gap = 14, padding = { 0, 4 } },
					ui.row {
						class = "sw-filter-tab",
						selected = state.filter == "all",
						align = "center",
						msg = { set_filter = "all" },
						ui.text {
							"All",
							style = {
								font_size = 12,
								color = if state.filter == "all" then "st-ink" else "st-muted",
							},
							weight = if state.filter == "all" then "semibold" else "normal",
						},
					},
					ui.row {
						class = "sw-filter-tab",
						selected = state.filter == "active",
						align = "center",
						msg = { set_filter = "active" },
						ui.text {
							"Active",
							style = {
								font_size = 12,
								color = if state.filter == "active" then "st-ink" else "st-muted",
							},
							weight = if state.filter == "active" then "semibold" else "normal",
						},
						ui.row {
							class = "sw-filter-count",
							align = "center",
							ui.text { tostring(active_count), style = { font_size = 10.5, color = "st-muted", weight = "medium" } },
						},
					},
				},
			},
			-- Scrollable navigation list
			ui.column {
				grow = true,
				scroll = true,
				style = { padding = { 2, 10, 12, 10 }, gap = 2 },
				table.unpack(nav_rows),
			},
		}

		local right_header = ui.row {
			height = 46,
			shrink = false,
			drag = true,
			align = "center",
			style = {
				background = pfx .. "-canvas",
				border = "bottom",
				border_color = pfx .. "-divider",
				padding = { 0, 16, 0, 14 },
				gap = 10,
			},
			nav_buttons {
				back = "nav-back",
				forward = "nav-forward",
				can_back = state.history_idx > 1,
				can_forward = state.history_idx < #state.history,
				small = true,
			},
			ui.text { current_title, class = "sw-header-title", truncate = true },
			ui.spacer(),
			state.skin_override ~= "auto" and ui.row {
				class = "tag-pill",
				state = "accent",
				align = "center",
				msg = { set_skin = "auto" },
				tooltip = "Click to return to automatic OS detection",
				ui.text { `Preview: {skin}`, size = "small" },
			},
			icon_button {
				icon = "sun-moon",
				tooltip = "Toggle Light / Dark appearance",
				command = "toggle-theme",
			},
			show_window_btns and ui.row {
				align = "center",
				style = { gap = 2, padding = { left = 6 } },
				icon_button { icon = "window-minimize", tooltip = "Minimize", command = "minimize" },
				icon_button {
					icon = if window.maximized then "window-restore" else "window-maximize",
					tooltip = if window.maximized then "Restore" else "Maximize",
					command = "maximize",
				},
				ui.row {
					class = "icon-button sw-close",
					width = 28,
					height = 28,
					align = "center",
					justify = "center",
					tooltip = "Close",
					command = "close-window" :: any,
					ui.icon { name = "window-close", size = "small" },
				},
			},
		}

		local footer = ui.row {
			height = 38,
			shrink = false,
			align = "center",
			style = {
				background = pfx .. "-footer",
				border = "top",
				border_color = pfx .. "-border",
				padding = { 0, 14 },
				gap = 10,
			},
			ui.column { class = "conn-dot", state = dot_state, width = 7, height = 7, shrink = false },
			ui.text { footer_status, style = { font_size = 12, color = "st-muted" }, truncate = true },
			version and ui.text { "· v" .. version, style = { font_size = 12, color = "st-muted" } },
			ui.spacer(),
			m and m.active_model and ui.text { m.active_model, style = { font_size = 11.5, color = "st-muted" }, truncate = true },
			ui.button {
				"Reload",
				icon = "rotate-cw",
				small = true,
				variant = "outline",
				msg = "reload-current",
			},
		}

		return ui.column {
			grow = true,
			gap = "none",
			keys = {
				["secondary-f"] = "focus-search",
				["secondary-["] = "nav-back",
				["secondary-]"] = "nav-forward",
			},
			ui.row {
				grow = true,
				gap = "none",
				left_pane,
				ui.column {
					grow = true,
					gap = "none",
					style = { background = pfx .. "-canvas" },
					right_header,
					first_approval and approval_banner {
						count = #approvals,
						command = first_approval.command,
						deny = {
							answer = first_approval.sessionKey or "main",
							permission = first_approval.requestId,
							option = "denied",
							expected_generation = app.moltis.generation,
						},
						to = "provider:moltis",
						open = {
							review_session = first_approval.sessionKey or app.moltis.selected_session or "main",
							generation = app.moltis.generation,
						},
						open_to = "settings-window",
					},
					ui.column {
						grow = true,
						gap = "none",
						ui.mount {
							"settings-page",
							id = "content",
							props = {
								page = state.page,
								window_revision = state.window_revision,
							},
						},
					},
				},
			},
			footer,
		}
	end,
}
