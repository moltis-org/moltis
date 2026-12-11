-- Chat window controls.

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

		local is_demo = m and m.demo == true
		local show_feedback = app.capabilities and app.capabilities.acp == true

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
