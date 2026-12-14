-- Logs workspace: live daemon log viewer with level filters, search query,
-- manual refresh, and direct download link.

local settings_tabs = use "settings-tabs"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	loading: boolean,
	level: string,
	search: string,
	entries: { any },
	status: any,
	error: string?,
}

local LEVELS: { string } = { "ALL", "ERROR", "WARN", "INFO", "DEBUG", "TRACE" }

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function fetch_logs(state: State): { any }
	local params: { [string]: any } = { limit = 200 }
	if state.level ~= "ALL" then
		params.level = string.lower(state.level)
	end
	if state.search ~= "" then
		params.search = state.search
	end
	return {
		rpc("logs.list", params, "lg-list"),
		rpc("logs.status", {}, "lg-status"),
	}
end

local function level_tone(level: string): string?
	local u = string.upper(level)
	if u == "ERROR" then
		return "danger"
	elseif u == "WARN" then
		return "warning"
	elseif u == "INFO" then
		return "accent"
	end
	return nil
end

local function initial_state(): State
	return {
		loading = false,
		level = "ALL",
		search = "",
		entries = {},
		status = nil,
		error = nil,
	}
end

return mod {
	title = "Logs",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, fetch_logs(state)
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
			if msg.value and msg.value.connected and #state.entries == 0 and not state.loading then
				state.loading = true
				return state, fetch_logs(state)
			end
		elseif type(msg) == "table" and msg.set_level then
			state.level = msg.set_level
			state.loading = true
			return state, fetch_logs(state)
		elseif type(msg) == "table" and msg.msg == "search" then
			state.search = msg.value or ""
		elseif msg == "submit-search" or (type(msg) == "table" and msg.msg == "submit-search") then
			state.loading = true
			return state, fetch_logs(state)
		elseif type(msg) == "table" and msg.reply == "lg-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.entries = msg.data.entries or msg.data.logs or msg.data
			elseif not msg.ok then
				state.error = msg.error or "Failed to load logs"
			end
		elseif type(msg) == "table" and msg.reply == "lg-status" then
			if msg.ok then
				state.status = msg.data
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
		local web_url = app.moltis and app.moltis.web_url
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				scroll = true,
				settings_hero {
					title = "Logs",
					description = "Daemon tracing log buffer with level and text filtering.",
					icon = "scroll-text",
					color = "#57534e",
					gradient = "180deg, #78716c, #44403c",
					skin = skin,
				},
				settings_empty {
					icon = "scroll-text",
					skin = skin,
					title = "Connect to inspect daemon logs",
					description = "Live tracing entries will appear here once connected to a Moltis server.",
				},
			}
		end

		local level_options: { any } = {}
		for _, lv in LEVELS do
			table.insert(level_options, { id = lv, label = lv, msg = { set_level = lv } })
		end

		local rows: { any } = {}
		for idx, e in state.entries do
			local lv = string.upper(e.level or "INFO")
			local target = e.target or ""
			local message = e.message or e.msg or ""
			table.insert(rows, ui.row {
				key = tostring(e.id or idx),
				class = "code-box",
				align = "start",
				gap = "small",
				ui.row { class = "tag-pill", state = level_tone(lv), ui.text { lv, size = "small", weight = "medium" } },
				target ~= "" and ui.text { target, size = "small", tone = "muted" },
				ui.column { grow = true, ui.text { message, size = "small", wrap = true } },
			})
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Logs",
				description = "Daemon tracing log buffer with level and text filtering.",
				icon = "scroll-text",
				color = "#57534e",
				gradient = "180deg, #78716c, #44403c",
				skin = skin,
				web_url and ui.button { "Download", icon = "download", small = true, variant = "outline", to = "app:open", msg = web_url .. "/api/logs/download" },
				ui.button { if state.loading then "Loading…" else "Refresh", icon = "rotate-cw", small = true, variant = "outline", msg = "load" },
			},
			settings_group {
				title = "Filter Buffer",
				padded = true,
				skin = skin,
				ui.row {
					gap = "small",
					align = "center",
					wrap = true,
					settings_tabs { selected = state.level, skin = skin, options = level_options },
					ui.input {
						id = "lg-search",
						value = state.search,
						placeholder = "Filter target or message (Enter)…",
						change = "search",
						submit = "submit-search",
						grow = true,
					},
				},
			},
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			#rows > 0 and ui.column { gap = "small", table.unpack(rows) }
				or settings_empty {
					icon = "scroll-text",
					skin = skin,
					title = if state.loading then "Loading logs…" else "No log entries match",
					description = "Try switching the log level to ALL or clearing the search filter.",
				},
		}
	end,
}
