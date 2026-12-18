return mod {
	window = { titlebar = "hidden", traffic_lights = { x = 18, y = 21 }, size = { width = 1160, height = 820 }, remember = false },
	view = function()
		return ui.column { grow = true, gap = "none", ui.mount "settings" }
	end,
}
