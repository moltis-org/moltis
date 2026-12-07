-- Top title bar: macOS traffic-light spacing, sidebar toggle, brand & mode pill
-- (All-in-One vs Remote Assistant), ⌘K Command Palette trigger, active server
-- switcher, and theme switch.

return mod {
	title = "Title bar",

	styles = {
		[".tb"] = {
			background = "chrome",
			border = "bottom",
			border_color = "border",
			padding = { 0, 12, 0, 0 },
			gap = 10,
		},
		[".tb-cmd"] = {
			border = true,
			border_color = "border",
			background = "background",
			radius = 8,
			padding = { 3, 10 },
			gap = 8,
			color = "muted-foreground",
		},
		[".tb-cmd:hover"] = { background = "row-hover", color = "foreground" },
		[".tb-server"] = {
			border = true,
			border_color = "border",
			background = "background",
			radius = 999,
			padding = { 3, 10 },
			gap = 6,
		},
		[".tb-server:hover"] = { background = "row-hover" },
		[".tb-brand"] = { gap = 6 },
		[".tb-feedback"] = { width = 26, height = 26, radius = 6 },
	},

	init = function()
		return {}
	end,

	update = function(state)
		return state
	end,

	view = function(_state, app: any)
		local m = app.moltis
		local window = app.window
		local inset = if window and window.platform == "macos" and window.titlebar == "hidden" and not window.fullscreen
			then 78
			else 12

		local connected = m and m.connected == true
		local phase_kind = m and m.phase and m.phase.kind or "connecting"
		local dot_state = if connected
			then "connected"
			elseif phase_kind == "connecting" or phase_kind == "reconnecting" then "connecting"
			else "offline"

		local server_label = if m and m.active_server
			then m.active_server.name
			else "No server selected"

		local is_remote = m and m.mode == "remote"
		local is_demo = m and m.demo == true
		local show_feedback = app.capabilities and app.capabilities.acp == true
		local mode_label = if is_remote then "Remote Assistant" else "All-in-One"

		return ui.row {
			class = "tb",
			drag = true,
			grow = true,
			height = 36,
			align = "center",
			ui.row { width = inset, shrink = false },
			ui.button {
				icon = "panel-left",
				small = true,
				variant = "ghost",
				tooltip = "Toggle sidebar (⌘B)",
				to = "shell",
				msg = "toggle-sidebar",
			},
			ui.row {
				class = "tb-brand",
				align = "center",
				ui.icon { name = "bot", size = "small" },
				ui.text { "Moltis", weight = "semibold" },
			},
			ui.row {
				class = "mode-pill",
				state = if is_remote then "remote" else nil,
				align = "center",
				gap = "small",
				ui.icon { name = if is_remote then "globe" else "cpu", size = "small" },
				ui.text { mode_label, size = "small", weight = "medium" },
			},
			is_demo and ui.row {
				class = "tag-pill",
				state = "accent",
				align = "center",
				gap = "small",
				ui.icon { name = "sparkles", size = "small" },
				ui.text { "Demo Mode", size = "small", weight = "semibold" },
			},
			is_demo and ui.button {
				"Exit Demo",
				small = true,
				variant = "ghost",
				tooltip = "Leave Demo Mode and reconnect to a real Moltis server",
				to = "provider:moltis",
				msg = { exit_demo = true },
			},
			ui.spacer(),
			ui.row {
				class = "tb-cmd",
				align = "center",
				to = "palette",
				msg = "open",
				tooltip = "Open Command Palette (⌘K)",
				ui.icon { name = "search", size = "small" },
				ui.text { "Jump to page or chat…", size = "small" },
				ui.text { "⌘K", size = "small", tone = "muted" },
			},
			ui.row {
				class = "tb-server",
				align = "center",
				to = "shell",
				msg = { page = "servers" },
				tooltip = "Manage servers & connection mode (⌘⇧S)",
				ui.column { class = "conn-dot", state = dot_state, width = 7, height = 7, shrink = false },
				ui.text { server_label, size = "small", weight = "medium" },
				ui.icon { name = "chevron-down", size = "small" },
			},
			show_feedback and ui.row {
				class = "tb-feedback",
				align = "center",
				justify = "center",
				ui.mount "feedback",
			},
			ui.button {
				icon = "sun-moon",
				small = true,
				variant = "ghost",
				tooltip = "Toggle light / dark theme",
				command = "toggle-theme",
			},
		}
	end,
}
