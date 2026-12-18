return style {
	font_size = 14,
	mono = { family = "Menlo", size = 12 },
	radius = 8,
	colors = {
		background = "#f9f9fb", foreground = "#202531", card = "#ffffff",
		border = "#dde1e8", accent = "#176fec", ["muted-foreground"] = "#687385",
	},
	rules = {
		input = { radius = 8, padding = { 7, 10 }, font_size = 13, border = true, border_color = "#d7dce4" },
		[".hit:hover"] = { background = "#8795ad24" },
		[".action:hover"] = { opacity = 0.8 },
		[".field-code"] = { padding = 12, border = false, radius = 0 },
		[".filter"] = { background = "#171b23", color = "#d6deeb", border_color = "#3a404b", font_size = 12, padding = { 4, 8 } },
		overlay = { radius = 15, border = true, border_color = "#808ba433", shadow = "0 18px 50px #17253644" },
	},
}
