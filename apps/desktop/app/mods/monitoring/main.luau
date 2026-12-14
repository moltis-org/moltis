-- Monitoring & Metrics workspace: live daemon telemetry, token usage & cost
-- breakdown, LLM/tool counters, and historical sparklines using Moonframe's
-- `stat-tile` and `sparkline` components.

local stat_tile = use "stat-tile"
local sparkline = use "sparkline"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	loading: boolean,
	metrics: any,
	history: { any },
	usage: any,
	cost: any,
	error: string?,
}

local function http_get(path: string, id: string): any
	return { to = "provider:moltis", msg = { http = { method = "GET", path = path }, id = id } }
end

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		http_get("/api/metrics", "mon-metrics"),
		http_get("/api/metrics/history", "mon-history"),
		rpc("usage.status", {}, "mon-usage"),
		rpc("usage.cost", {}, "mon-cost"),
	}
end

local function fmt_num(n: any): string
	if type(n) ~= "number" then
		return "0"
	end
	if n >= 1000000 then
		return string.format("%.1fM", n / 1000000)
	elseif n >= 1000 then
		return string.format("%.1fk", n / 1000)
	end
	return tostring(math.floor(n))
end

local function normalize_series(points: { any }, key: string, second: string?): { number }
	local raw: { number } = {}
	local max_v = 1
	for _, pt in points do
		local v = (tonumber(pt[key]) or 0) + (if second then tonumber(pt[second]) or 0 else 0)
		table.insert(raw, v)
		if v > max_v then
			max_v = v
		end
	end
	local norm: { number } = {}
	for _, v in raw do
		table.insert(norm, math.clamp(v / max_v, 0, 1))
	end
	return norm
end

local function initial_state(): State
	return {
		loading = false,
		metrics = nil,
		history = {},
		usage = nil,
		cost = nil,
		error = nil,
	}
end

return mod {
	title = "Monitoring",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, load_all()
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
			if msg.value and msg.value.connected and state.metrics == nil and not state.loading and not state.error then
				state.loading = true
				return state, load_all()
			end
		elseif type(msg) == "table" and msg.reply == "mon-metrics" then
			state.loading = false
			if msg.ok then
				state.metrics = msg.data
			elseif msg.status == 503 then
				state.error = "Metrics collection is disabled in moltis.toml."
			else
				state.error = msg.error or "Failed to load metrics"
			end
		elseif type(msg) == "table" and msg.reply == "mon-history" then
			if msg.ok and type(msg.data) == "table" then
				state.history = msg.data.points or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "mon-usage" then
			if msg.ok then
				state.usage = msg.data
			end
		elseif type(msg) == "table" and msg.reply == "mon-cost" then
			if msg.ok then
				state.cost = msg.data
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
					title = "Monitoring & Metrics",
					description = "LLM completions, token usage, tool executions, and historical telemetry.",
					icon = "activity",
					color = "#0891b2",
					gradient = "180deg, #22d3ee, #0e7490",
					skin = skin,
				},
				settings_empty {
					icon = "activity",
					skin = skin,
					title = "Connect to view live metrics",
					description = "Connect to a Moltis daemon to inspect completion counts, tokens, and estimated cost.",
				},
			}
		end

		local snap = (state.metrics and state.metrics.categories) or {}
		local llm = snap.llm or {}
		local tools = snap.tools or {}
		local sessions_stat = snap.session or {}

		local total_tokens = (tonumber(llm.input_tokens) or 0) + (tonumber(llm.output_tokens) or 0)
		local req_series = normalize_series(state.history, "llm_completions")
		local tok_series = normalize_series(state.history, "llm_input_tokens", "llm_output_tokens")

		local provider_rows: { any } = {}
		local by_provider = llm.by_provider or (type(state.cost) == "table" and state.cost.by_provider) or {}
		if type(by_provider) == "table" then
			for prov, entry in by_provider do
				if type(entry) == "table" then
					table.insert(provider_rows, settings_item {
						title = tostring(prov),
						description = `In: {fmt_num(entry.input_tokens or entry.inputTokens)} · Out: {fmt_num(entry.output_tokens or entry.outputTokens)}`,
						icon = "layers",
						entry.completions and ui.text { `{fmt_num(entry.completions)} calls`, size = "small", tone = "muted" },
					})
				end
			end
		end

		local total_cost = type(state.cost) == "table" and (state.cost.total_usd or state.cost.totalCostUsd)

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Monitoring & Metrics",
				description = "LLM completions, token usage, tool executions, and historical telemetry.",
				icon = "activity",
				color = "#0891b2",
				gradient = "180deg, #22d3ee, #0e7490",
				skin = skin,
				ui.button {
					if state.loading then "Refreshing…" else "Refresh",
					icon = if state.loading then "loader-circle" else "rotate-cw",
					small = true,
					variant = "outline",
					msg = "load",
				},
			},
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.metrics and not state.error and ui.row {
				gap = "normal",
				wrap = true,
				stat_tile {
					label = "LLM Completions",
					value = fmt_num(llm.completions_total),
					icon = "sparkles",
					detail = if llm.errors and llm.errors > 0 then `{llm.errors} errors` else "Healthy",
					width = 200,
					#req_series > 1 and sparkline { values = req_series, samples = math.min(#req_series, 24), height = 18 },
				},
				stat_tile {
					label = "Total Tokens",
					value = fmt_num(total_tokens),
					icon = "cpu",
					detail = `In {fmt_num(llm.input_tokens)} · Out {fmt_num(llm.output_tokens)}`,
					width = 200,
					#tok_series > 1 and sparkline { values = tok_series, samples = math.min(#tok_series, 24), height = 18 },
				},
				stat_tile {
					label = "Tool Executions",
					value = fmt_num(tools.total),
					icon = "wrench",
					detail = if tools.errors and tools.errors > 0 then `{tools.errors} failed` else "No failures",
					width = 200,
				},
				stat_tile {
					label = "Active Sessions",
					value = fmt_num(sessions_stat.active or #(app.moltis and app.moltis.sessions or {})),
					icon = "message-square",
					detail = if total_cost then string.format("Est. cost $%.4f", tonumber(total_cost) or 0) else "Connected",
					width = 200,
				},
			},
			#provider_rows > 0 and settings_group {
				title = "Usage by Provider",
				skin = skin,
				table.unpack(provider_rows),
			},
		}
	end,
}
