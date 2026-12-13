-- Render only the supported data fields. A card's messages are opaque data
-- sent back to its own sandbox. No node supplies Moonframe actions or targets.
local progress = use "progress"
local slider = use "slider"
local bars = use "bar-chart"
local lines = use "line-chart"
local code = use "code-view"
local pill = use "status-pill"

local function str(v: any): string
	return if type(v) == "string" or type(v) == "number" then tostring(v) else ""
end

local function num(v: any, default: number)
	return if type(v) == "number" and math.abs(v) < 1e10 then v else default
end

local function chart(node: any)
	local buckets, labels, values = {}, {}, {}
	local low, high = 0, 1
	for i, p in node.points or {} do
		if i > 48 then break end
		local value = num(p.value, 0)
		low, high = math.min(low, value), math.max(high, value)
		table.insert(values, value)
		table.insert(labels, str(p.label))
		table.insert(buckets, { label = str(p.label), values = { math.max(0, value) } })
	end
	assert(#values > 0)
	return ui.column {
		node.label and ui.text { str(node.label), weight = "medium", wrap = true },
		if node.kind == "line" and #values > 1 then lines {
			labels = labels, series = { { points = values } }, min = low, max = high, height = 110, width = 320,
		} else bars { buckets = buckets, height = 110, grow = true, axis = true, ticks = 3, unit = str(node.unit) },
	}
end

local function control(node: any, key: string)
	local id = str(node.id)
	local change = { field = id }
	local label = str(node.label)
	if node.element == "input" then
		return ui.column {
			gap = "small", ui.text { label, size = "small" },
			ui.input { id = key, value = str(node.value), placeholder = str(node.placeholder), change = change },
		}
	elseif node.element == "slider" then
		local low, high = num(node.min, 0), num(node.max, 100)
		assert(low < high)
		return slider {
			min = low, max = high, step = math.max(0.001, num(node.step, 1)),
			value = math.clamp(num(node.value, low), low, high), label = label, change = change,
		}
	end
	local options = {}
	for i, option in node.options do
		if i > 12 then break end
		table.insert(options, ui.button {
			str(option), small = true, variant = if option == node.value then "primary" else "outline",
			msg = { event = { id = id, value = str(option) } },
		})
	end
	return ui.column {
		gap = "small", label ~= "" and ui.text { label, size = "small" },
		ui.row { wrap = true, gap = "small", table.unpack(options) },
	}
end

local function draw(node: any, budget: any, key: string): any
	budget.count += 1
	assert(budget.count <= 400)
	if type(node) ~= "table" then return ui.text { str(node), wrap = true } end
	local kind = node.element
	if kind == "text" then
		return ui.text {
			str(node.text), wrap = true, weight = if node.weight == "bold" then "bold" else "normal",
			size = if node.size == "large" then "large" elseif node.size == "small" then "small" else "normal",
			class = if node.tone == "muted" then "widget-muted" else nil,
		}
	elseif kind == "badge" then
		local tones = { success = true, warning = true, danger = true, accent = true }
		return pill { label = str(node.text), tone = if tones[node.tone] then node.tone else "neutral" }
	elseif kind == "metric" then
		return ui.column {
			grow = true, gap = "small",
			ui.text { str(node.label), size = "small", class = "widget-muted", wrap = true },
			ui.text { str(node.value), size = "large", weight = "semibold", wrap = true },
		}
	elseif kind == "button" or kind == "toggle" then
		return ui.button {
			str(node.label or node.name), small = true, variant = if node.filled == true then "primary" else "outline",
			icon = if kind == "toggle" then (if node.on then "circle-check" else "circle") else nil,
			disabled = node.disabled == true or node.msg == nil,
			msg = { event = node.msg },
		}
	elseif kind == "link" then
		local url = str(node.url)
		return ui.button {
			str(node.label), icon = "arrow-up-right", variant = "outline", small = true, tooltip = url,
			to = "chat", msg = { msg = "action-link", url = url },
		}
	elseif kind == "slider" or kind == "input" or kind == "select" or kind == "tabs" then
		return control(node, key)
	elseif kind == "progress" or kind == "meter" then
		return progress { label = str(node.label), value = math.clamp(num(node.value, 0), 0, 1), busy = node.value == nil }
	elseif kind == "divider" then
		return ui.divider {}
	elseif kind == "spacer" then
		return ui.spacer()
	elseif kind == "icon" then
		return ui.icon { name = "sparkles", size = "small" }
	elseif kind == "code" then
		return code { text = str(node.text), height = 140 }
	elseif kind == "diagram" then
		local source = str(node.source)
		assert(not string.find(source, "```", 1, true))
		return ui.markdown { text = "```mermaid\n" .. source .. "\n```" }
	elseif kind == "chart" then
		return chart(node)
	elseif kind == "table" then
		local rows = {}
		for i = 0, math.min(64, #node.rows) do
			local row = node.rows[i]
			local cells = {}
			for j, col in node.columns do
				if j > 8 then break end
				local value = if i == 0 then str(if type(col) == "table" then col.title else col) else row.children[j]
				table.insert(cells, ui.column { grow = true, width = 1, draw(value, budget, key .. "-" .. i .. "-" .. j) })
			end
			table.insert(rows, ui.row {
				align = "center", class = if i == 0 then "widget-muted" else nil,
				msg = row and row.msg and { event = row.msg },
				row and row.selected ~= nil and ui.icon { name = if row.selected then "circle-check" else "circle", size = "small" },
				table.unpack(cells),
			})
		end
		return ui.column { table.unpack(rows) }
	end
	assert(kind == "card" or kind == "column" or kind == "row" or kind == "list" or kind == "tooltip")
	local children = {}
	if node.title and key ~= "field" then table.insert(children, ui.text { str(node.title), weight = "semibold", wrap = true }) end
	for i, child in node.children or {} do
		table.insert(children, draw(child, budget, key .. "-" .. i))
	end
	local click = node.msg and { event = node.msg }
	if kind == "row" then
		return ui.row { align = "center", wrap = true, gap = node.gap, msg = click, table.unpack(children) }
	end
	return ui.column {
		tooltip = if kind == "tooltip" then str(node.text) else nil,
		gap = node.gap, msg = click, table.unpack(children),
	}
end

return component {
	title = "Interactive reply",
	category = "Agents",
	icon = "panels-top-left",
	description = "A sandboxed Luau component in an assistant reply.",
	when = "For a complete sheprd-luau fence in an answer.",
	props = { id = "stable card identity", source = "Luau source sent only to reply-cards" },
	styles = {
		[".widget-icon"] = { color = "accent" },
		[".widget-result"] = { background = "accent/10", radius = 8, padding = { 6, 10 } },
		[".widget-muted"] = { color = "muted-foreground" },
		[".widget-box"] = { padding = 14, gap = 12, background = "card", border = true, border_color = "border", radius = 12 },
	},
	example = { id = "sample", source = "return sheprd.mod { view = function() return 'Example' end }" },
	init = function(previous: any)
		return previous or {}
	end,
	update = function(state: any, msg: any, props: any)
		if msg == "source" then
			state.show = not state.show
		elseif msg == "draft" and state.draft then
			return state, { { to = "parent", msg = { msg = "draft", value = state.draft } } }
		elseif type(msg) == "table" and msg.rendered then
			return msg.rendered
		elseif type(msg) == "table" and msg.failed then
			return { failed = true, show = true }
		elseif msg == "load" or type(msg) == "table" and (msg.event ~= nil or msg.field) then
			local event = nil
			if msg ~= "load" then
				event = if msg.field then { id = msg.field, value = msg.value } else msg.event
			end
			state.busy = true
			return state, { { to = "provider:reply-cards", msg = if msg == "load" then { source = props.source } else { token = state.token, event = event } } }
		end
	end,
	build = function(props: any, state: any)
		local ok, content = true, nil
		if state.tree then
			ok, content = pcall(draw, state.tree, { count = 0 }, "field")
		end
		local failed = state.failed or not ok
		local title = if type(state.tree) == "table" then str(state.tree.title) else ""
		return ui.column {
			class = "widget-box", max_width = 540,
			ui.row {
				align = "center",
				ui.icon { name = "panels-top-left", size = "small", class = "widget-icon" },
				ui.text {
					if failed then "Unable to display this card" elseif title ~= "" then title else "Interactive card",
					weight = "semibold", truncate = true,
				},
				ui.spacer(),
				ui.button { icon = "code", variant = "ghost", small = true, tooltip = "Show source", msg = "source" },
				ui.button {
					if state.tree then "Reset" else "Open card", disabled = state.busy == true, small = true,
					variant = if state.tree then "ghost" else "outline", msg = "load",
				},
			},
			if ok then content else nil,
			(state.show or not ok) and code { text = props.source, language = "lua", height = 160 },
			state.draft and ui.row {
				class = "widget-result", align = "center", tooltip = state.draft,
				ui.icon { name = "circle-check", class = "widget-icon", size = "small" },
				ui.column { grow = true, ui.text { state.summary or state.draft, wrap = true } },
				ui.button { "Add to draft", small = true, variant = "primary", msg = "draft" },
			},
		}
	end,
}
