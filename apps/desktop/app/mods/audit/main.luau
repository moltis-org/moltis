-- Network Audit workspace: inspect outbound sandbox/proxy network requests,
-- allowed/denied decisions, and filter by domain or decision.

type State = {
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
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				state = initial_state()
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
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				align = "center",
				justify = "center",
				ui.text { "Connect to a Moltis daemon to inspect network audit logs.", tone = "muted" },
			}
		end

		local rows: { any } = {}
		for idx, e in state.entries do
			local dec = string.lower(e.decision or e.action or "")
			local allowed = dec == "allow" or dec == "allowed"
			table.insert(rows, ui.row {
				key = tostring(e.id or idx),
				class = "page-card",
				align = "center",
				gap = "small",
				ui.row {
					class = "tag-pill",
					state = if allowed then "success" else "danger",
					ui.text { if allowed then "Allowed" else (e.decision or "Denied"), size = "small" },
				},
				ui.text { `{e.method or "CONNECT"} {e.domain or e.host or ""}{if e.port then ":" .. tostring(e.port) else ""}`, size = "small", weight = "medium", truncate = true },
				ui.spacer(),
				e.reason and ui.text { e.reason, size = "small", tone = "muted" },
			})
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			ui.row {
				align = "center",
				gap = "small",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { "Network Audit", size = "title", weight = "semibold" },
					ui.text { "Outbound sandbox proxy audit trail showing allowed and blocked domains.", size = "small", tone = "muted" },
				},
				ui.button { "Refresh", icon = "rotate-cw", variant = "outline", msg = "load" },
			},
			type(state.stats) == "table" and ui.row {
				gap = "small",
				ui.row { class = "tag-pill", ui.text { `Total: {state.stats.total or 0}`, size = "small" } },
				ui.row { class = "tag-pill", state = "success", ui.text { `Allowed: {state.stats.allowed or 0}`, size = "small" } },
				ui.row { class = "tag-pill", state = "danger", ui.text { `Denied: {state.stats.denied or 0}`, size = "small" } },
			},
			ui.row {
				gap = "small",
				align = "center",
				ui.button { "All", small = true, variant = if state.filter_decision == "all" then "primary" else "outline", msg = { decision = "all" } },
				ui.button { "Allowed", small = true, variant = if state.filter_decision == "allowed" then "primary" else "outline", msg = { decision = "allowed" } },
				ui.button { "Denied", small = true, variant = if state.filter_decision == "denied" then "primary" else "outline", msg = { decision = "denied" } },
				ui.input {
					id = "na-search",
					value = state.search,
					placeholder = "Filter by domain (Enter)…",
					change = "search",
					submit = "submit-search",
					grow = true,
				},
			},
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			ui.column {
				grow = true,
				scroll = true,
				gap = "small",
				#rows > 0 and ui.column { gap = "none", table.unpack(rows) } or ui.text { if state.loading then "Loading audit entries…" else "No network audit entries recorded.", size = "small", tone = "muted" },
			},
		}
	end,
}
