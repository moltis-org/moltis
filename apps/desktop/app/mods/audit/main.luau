-- Network Audit workspace: inspect outbound sandbox/proxy network requests,
-- allowed/denied decisions, and filter by domain or decision.

local settings_tabs = use "settings-tabs"
local status_pill = use "status-pill"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	loading: boolean,
	filter_decision: string,
	search: string,
	entries: { any },
	stats: any,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(state: State): { any }
	local params: { [string]: any } = { limit = 200 }
	if state.filter_decision ~= "all" then
		params.decision = state.filter_decision
	end
	if state.search ~= "" then
		params.domain = state.search
	end
	return {
		rpc("network.audit.list", params, "na-list"),
		rpc("network.audit.stats", {}, "na-stats"),
	}
end

local function initial_state(): State
	return {
		loading = false,
		filter_decision = "all",
		search = "",
		entries = {},
		stats = nil,
		error = nil,
	}
end

return mod {
	title = "Network Audit",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, load_all(state)
		elseif type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				local skin_override = state.skin_override
				state = initial_state()
				state.skin_override = skin_override
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and state.stats == nil and not state.loading then
				state.loading = true
				return state, load_all(state)
			end
		elseif type(msg) == "table" and msg.decision then
			state.filter_decision = msg.decision
			state.loading = true
			return state, load_all(state)
		elseif type(msg) == "table" and msg.msg == "search" then
			state.search = msg.value or ""
		elseif msg == "submit-search" or (type(msg) == "table" and msg.msg == "submit-search") then
			state.loading = true
			return state, load_all(state)
		elseif type(msg) == "table" and msg.reply == "na-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.entries = msg.data.entries or msg.data
			elseif not msg.ok then
				state.error = msg.error or "Failed to load network audit entries"
			end
		elseif type(msg) == "table" and msg.reply == "na-stats" then
			if msg.ok then
				state.stats = msg.data
			end
		end
	end,

	view = function(state: State, app: any)
		local skin = if state.skin_override == "macos" or state.skin_override == "windows" or state.skin_override == "linux"
			then state.skin_override
			elseif app.window and app.window.platform == "windows" then "windows"
			elseif app.window and app.window.platform == "linux" then "linux"
			else "macos"
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				scroll = true,
				settings_hero {
					title = "Network Audit",
					description = "Outbound sandbox proxy audit trail showing allowed and blocked domains.",
					icon = "shield-check",
					color = "#e11d48",
					gradient = "180deg, #fb7185, #be123c",
					skin = skin,
				},
				settings_empty {
					icon = "shield-check",
					skin = skin,
					title = "Connect to inspect network audit logs",
					description = "Outbound sandbox traffic decisions appear here once connected to a daemon.",
				},
			}
		end

		local rows: { any } = {}
		for idx, e in state.entries do
			local dec = string.lower(e.decision or e.action or "")
			local allowed = dec == "allow" or dec == "allowed"
			local target = `{e.method or "CONNECT"} {e.domain or e.host or ""}{if e.port then ":" .. tostring(e.port) else ""}`
			table.insert(rows, settings_item {
				title = target,
				description = e.reason or (if allowed then "Permitted by proxy policy" else "Blocked by proxy policy"),
				badge = status_pill {
					label = if allowed then "Allowed" else (e.decision or "Denied"),
					tone = if allowed then "success" else "danger",
					dot = true,
				},
			})
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Network Audit",
				description = "Outbound sandbox proxy audit trail showing allowed and blocked domains.",
				icon = "shield-check",
				color = "#e11d48",
				gradient = "180deg, #fb7185, #be123c",
				skin = skin,
				ui.button { "Refresh", icon = "rotate-cw", small = true, variant = "outline", msg = "load" },
			},
			type(state.stats) == "table" and settings_group {
				title = "Overview",
				skin = skin,
				settings_item {
					title = "Proxy Decisions",
					description = "Totals recorded by the outbound sandbox filter.",
					status_pill { label = `Total: {state.stats.total or 0}` },
					status_pill { label = `Allowed: {state.stats.allowed or 0}`, tone = "success", dot = true },
					status_pill { label = `Denied: {state.stats.denied or 0}`, tone = "danger", dot = true },
				},
			},
			settings_group {
				title = "Filter Traffic",
				padded = true,
				skin = skin,
				ui.row {
					gap = "small",
					align = "center",
					settings_tabs {
						selected = state.filter_decision,
						skin = skin,
						options = {
							{ id = "all", label = "All", msg = { decision = "all" } },
							{ id = "allowed", label = "Allowed", msg = { decision = "allowed" } },
							{ id = "denied", label = "Denied", msg = { decision = "denied" } },
						},
					},
					ui.input {
						id = "na-search",
						value = state.search,
						placeholder = "Filter by domain (Enter)…",
						change = "search",
						submit = "submit-search",
						grow = true,
					},
				},
			},
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			#rows > 0 and settings_group { title = `Audit Entries ({#rows})`, skin = skin, table.unpack(rows) }
				or settings_empty {
					icon = "shield-check",
					skin = skin,
					title = if state.loading then "Loading audit entries…" else "No network audit entries recorded",
					description = "When sandboxed agents make outbound requests, allowed and denied domains will be logged here.",
				},
		}
	end,
}
