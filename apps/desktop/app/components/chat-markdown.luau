-- Moonframe's agent-chat delegates answers to this component. Keep ordinary
-- Markdown callers working too (message-row and the component gallery).
local reply_actions = use "reply-actions"
local chat_message = use "chat-message"
local widget = use "reply-widget"
local progress = use "progress"
local diff_view = use "diff-view"
local task_check = use "task-check"

local function draft(value: string, icon: any)
	return ui.button {
		value, icon = icon, small = true, variant = "outline",
		tooltip = "Put this in the message box to review before sending",
		msg = { msg = "draft", value = value },
	}
end

local function choices(items: { string }, icon: any)
	local buttons = {}
	for _, item in items do
		table.insert(buttons, draft(item, icon))
	end
	return ui.row { wrap = true, gap = "small", table.unpack(buttons) }
end

local function actions(items: { any })
	local buttons = {}
	for i, item in items do
		table.insert(buttons, ui.button {
			if item.expired then item.label .. " (expired)" else item.label,
			icon = if item.expired then "clock" else "arrow-up-right",
			variant = if i == 1 and not item.expired then "primary" else "outline",
			disabled = item.expired, tooltip = item.url,
			to = "chat", msg = { msg = "action-link", url = item.url, expires = item.expires },
		})
	end
	return ui.row { gap = "small", wrap = true, table.unpack(buttons) }
end

local function changes(part: any)
	local path = part.title
	local lines = {}
	for line in string.gmatch(part.text, "[^\n]+") do
		local file = string.match(line, "^file:%s*(.+)")
		if file then
			path = file
		else
			local sign = string.sub(line, 1, 1)
			local kind = if sign == "+" then "add" elseif sign == "-" then "del" else "ctx"
			table.insert(lines, { kind = kind, text = if kind == "ctx" then line else string.sub(line, 2) })
		end
	end
	return diff_view { path = path, hunks = { { lines = lines } }, height = math.min(260, 60 + 24 * #lines) }
end

local function checklist(text: string)
	local rows = {}
	for line in string.gmatch(text, "[^\n]+") do
		local mark, label = string.match(line, "^%s*[-*] %[(.)%]%s*(.*)")
		table.insert(rows, ui.row {
			align = "center",
			mark and task_check { state = if string.lower(mark) == "x" then "done" else "open" },
			ui.text { label or line, wrap = true },
		})
	end
	return ui.column { gap = "small", table.unpack(rows) }
end

local icons: { [string]: any } = {
	progress = "activity", modal = "list-checks", urgent = "triangle-alert",
	runbook = "list-checks", spotlight = "scan", loud = "megaphone", slam = "sparkles",
}

local function card(part: any, link: any)
	local style = part.style
	if style == "diff" then
		return changes(part)
	end
	return ui.column {
		class = "reply-card", state = style, gap = "normal", max_width = if style == "progress" then 450 else 600,
		part.title ~= "" and ui.row {
			align = "center", gap = "small",
			icons[style] and ui.icon { name = icons[style], size = "small" },
			ui.text { part.title, weight = "semibold", wrap = true },
		},
		if style == "progress" and part.percent then
			progress { label = part.text, value = part.percent / 100, width = 420, tone = if part.percent == 100 then "success" else "accent" }
		elseif style == "runbook" then checklist(part.text)
		elseif part.text ~= "" then ui.markdown { text = part.text, link = link, class = "chat-markdown" }
		else nil,
		#part.choices > 0 and choices(part.choices, "reply"),
	}
end

return component {
	title = "Chat Markdown",
	category = "Content",
	icon = "message-square",
	description = "A streaming Markdown answer or a completed assistant reply with inline actions, progress, changes and choices.",
	when = "An answer in an agent chat. Action links are validated by the host. Suggestions edit the composer.",
	props = {
		["text"] = "Markdown or a projected assistant reply",
		["cursor"] = "show a streaming cursor",
		["link"] = "link click message",
		["to"] = "destination for links",
		["tooltips"] = "link tooltips by address",
	},
	styles = {
		[".chat-markdown"] = { padding = 0 },
		[".reply-card"] = { background = "card", border = true, border_color = "border", radius = 12, padding = { 12, 14 } },
		[".reply-card:slam"] = { background = "accent/10", border_color = "accent/30" },
		[".reply-card:gentle"] = { background = "muted", color = "muted-foreground" },
		[".reply-card:ink"] = { opacity = 0.12 },
		[".reply-card:hover"] = { opacity = 1 },
		[".reply-card:loud"] = { background = "warning/10", border_color = "warning/30" },
		[".reply-card:urgent"] = { background = "danger/10", border_color = "danger/30" },
		[".reply-card:spotlight"] = { border_color = "accent" },
		[".reply-footer"] = { color = "muted-foreground", gap = 6 },
	},
	example = { text = "A **Markdown** answer" },

	build = function(props: any)
		local reply = props.text
		local function markdown(text: string)
			return ui.markdown {
				class = "chat-markdown", text = if props.cursor then text .. " [](cursor:)" else text,
				stream = props.cursor, link = props.link, to = if props.link then props.to else nil,
				tooltips = props.tooltips,
			}
		end
		if type(reply) ~= "table" then
			return markdown(reply or "")
		end
		local body = {}
		if #reply.parts == 0 and #reply.suggestions == 0 then
			table.insert(body, markdown(reply.body))
		end
		for _, part in reply.parts do
			if part.kind == "markdown" then
				table.insert(body, markdown(part.text))
			elseif part.kind == "buttons" then
				table.insert(body, actions(part.items))
			elseif part.kind == "component" then
				table.insert(body, widget { id = part.id, source = part.source })
			elseif part.kind == "card" then
				table.insert(body, card(part, props.link))
			end
		end
		if not props.cursor then
			table.insert(body, ui.row {
				class = "reply-footer", align = "center", wrap = true,
				ui.button { icon = "copy", copy = reply.body, tooltip = "Copy reply as Markdown", small = true, variant = "ghost" },
				reply.actions and reply_actions(reply.actions),
				ui.button { "Save to Knowledge", icon = "bookmark", small = true, variant = "ghost", to = "chat",
					msg = { save_knowledge = reply.body, session = reply.actions and reply.actions.session,
						generation = reply.actions and reply.actions.generation, epoch = reply.actions and reply.actions.epoch } },
				#reply.suggestions > 0 and choices(reply.suggestions, "corner-down-right"),
			})
		end
		return ui.column {
			max_width = 820,
			chat_message { author = reply.author, table.unpack(body) },
		}
	end,
}
