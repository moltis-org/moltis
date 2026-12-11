-- Terminal workspace: multi-tab native terminal using Moonframe's `ui.terminal`
-- in All-in-One mode, and a clean Remote Assistant view with quick Web Terminal
-- launch when running in lightweight remote-control mode.

type Tab = {
	id: string,
	title: string,
}

type State = {
	tabs: { Tab },
	active: string,
	next_id: number,
}

return mod {
	title = "Terminal",

	styles = {
		[".term-bar"] = {
			background = "chrome",
			border = "bottom",
			border_color = "border",
			padding = { 6, 12 },
			gap = 6,
		},
		[".term-tab"] = {
			border = true,
			border_color = "border",
			background = "background",
			radius = 8,
			padding = { 3, 10 },
			gap = 6,
		},
		[".term-tab:active"] = {
			border_color = "accent",
			background = "row-active",
		},
	},

	init = function(previous: State?): State
		if previous and type(previous.tabs) == "table" and #previous.tabs > 0 then
			return previous
		end
		return {
			tabs = { { id = "term-1", title = "Shell 1" } },
			active = "term-1",
			next_id = 2,
		}
	end,

	update = function(state: State, msg: any)
		if msg == "new-tab" then
			local id = `term-{state.next_id}`
			local title = `Shell {state.next_id}`
			state.next_id += 1
			table.insert(state.tabs, { id = id, title = title })
			state.active = id
		elseif type(msg) == "table" and msg.select_tab then
			state.active = msg.select_tab
		elseif type(msg) == "table" and msg.close_tab then
			if #state.tabs > 1 then
				for i, t in state.tabs do
					if t.id == msg.close_tab then
						table.remove(state.tabs, i)
						break
					end
				end
				if state.active == msg.close_tab then
					state.active = state.tabs[1].id
				end
			end
		end
	end,

	view = function(state: State, app: any)
		local has_terminal = app.capabilities and app.capabilities.alacritty == true
		local m = app.moltis
		local web_url = m and m.web_url

		if not has_terminal then
			return ui.column {
				grow = true,
				align = "center",
				justify = "center",
				padding = "large",
				ui.column {
					class = "center-card",
					width = 480,
					gap = "normal",
					ui.row {
						align = "center",
						gap = "small",
						ui.icon { name = "terminal", size = "large" },
						ui.text { "Remote Terminal", size = "large", weight = "semibold" },
					},
					ui.text {
						"Local shell terminals are omitted from the lightweight Remote Assistant build. Open the connected server's web terminal or run sandboxed commands through Chat.",
						size = "small",
						tone = "muted",
						wrap = true,
					},
					ui.row {
						gap = "small",
						web_url and ui.button {
							"Open Remote Web Terminal",
							icon = "external-link",
							variant = "primary",
							to = "app:open",
							msg = web_url .. "/settings/terminal",
						},
						ui.button {
							"Back to Chat",
							icon = "message-square",
							variant = "outline",
							to = "shell",
							msg = { page = "chat" },
						},
					},
				},
			}
		end

		local tab_items: { any } = {}
		for _, t in state.tabs do
			local active = t.id == state.active
			table.insert(
				tab_items,
				ui.row {
					key = t.id,
					class = "term-tab",
					state = if active then "active" else nil,
					align = "center",
					msg = { select_tab = t.id },
					ui.icon { name = "terminal", size = "small" },
					ui.text { t.title, size = "small", weight = if active then "semibold" else "normal" },
					#state.tabs > 1 and ui.button {
						icon = "x",
						small = true,
						variant = "ghost",
						msg = { close_tab = t.id },
					},
				}
			)
		end

		return ui.column {
			grow = true,
			gap = "none",
			ui.row {
				class = "term-bar",
				shrink = false,
				align = "center",
				ui.row { gap = "small", table.unpack(tab_items) },
				ui.button {
					icon = "plus",
					small = true,
					variant = "ghost",
					tooltip = "New terminal tab",
					msg = "new-tab",
				},
				ui.spacer(),
				web_url and ui.button {
					"Daemon Web Terminal",
					icon = "external-link",
					small = true,
					variant = "ghost",
					to = "app:open",
					msg = web_url .. "/settings/terminal",
				},
			},
			ui.column {
				grow = true,
				padding = "none",
				ui.terminal { id = state.active },
			},
		}
	end,
}
