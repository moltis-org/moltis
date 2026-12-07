-- Moltis Desktop stylesheet: clean, high-contrast neutral surface with warm
-- Moltis accents that adapt to both light and dark themes.

return style {
	font_size = 13,
	radius = 8,

	colors = {
		accent = { light = "#2563eb", dark = "#60a5fa" },
		["accent-foreground"] = "#ffffff",
		background = { light = "#ffffff", dark = "#0c0d10" },
		foreground = { light = "#0f172a", dark = "#f1f5f9" },
		sidebar = { light = "#f8fafc", dark = "#111318" },
		card = { light = "#ffffff", dark = "#151821" },
		muted = { light = "#f1f5f9", dark = "#1c202b" },
		["muted-foreground"] = { light = "#64748b", dark = "#94a3b8" },
		border = { light = "#e2e8f0", dark = "#232836" },
		chrome = { light = "#f8fafc", dark = "#13161e" },
		secondary = { light = "#eef2f6", dark = "#1e2433" },
		success = { light = "#16a34a", dark = "#4ade80" },
		warning = { light = "#d97706", dark = "#fbbf24" },
		danger = { light = "#dc2626", dark = "#f87171" },
		["row-hover"] = { light = "#eef2f7", dark = "#1b202c" },
		["row-active"] = { light = "#e2e8f0", dark = "#232a3b" },
	},

	rules = {
		pane = { transition = "slide-fade normal ease-out" },
		[".moltis-sidebar-pane"] = { background = "sidebar", border = "right", border_color = "border" },
		[".moltis-main-pane"] = { background = "background" },

		-- Connection status dot
		[".conn-dot"] = { radius = 999 },
		[".conn-dot:connected"] = { background = "success" },
		[".conn-dot:connecting"] = { background = "warning" },
		[".conn-dot:offline"] = { background = "danger" },

		-- Mode pill
		[".mode-pill"] = {
			border = true,
			border_color = "border",
			background = "muted",
			radius = 999,
			padding = { 2, 8 },
			color = "muted-foreground",
		},
		[".mode-pill:remote"] = {
			border_color = "accent/40",
			background = "accent/10",
			color = "accent",
		},

		-- Shared feature page containers & cards
		[".page-shell"] = { padding = { 22, 28 }, gap = 16 },
		[".page-card"] = {
			background = "card",
			border = true,
			border_color = "border",
			radius = 10,
			padding = { 12, 14 },
			gap = 8,
		},
		[".page-card:active"] = { border_color = "accent" },
		[".page-form"] = {
			background = "card",
			border = true,
			border_color = "border",
			radius = 12,
			padding = { 16, 18 },
			gap = 12,
		},
		[".tag-pill"] = {
			background = "muted",
			border = true,
			border_color = "border",
			radius = 999,
			padding = { 1, 8 },
			color = "muted-foreground",
		},
		[".tag-pill:accent"] = {
			background = "accent/12",
			border_color = "accent/40",
			color = "accent",
		},
		[".tag-pill:success"] = {
			background = "success/12",
			border_color = "success/40",
			color = "success",
		},
		[".tag-pill:warning"] = {
			background = "warning/12",
			border_color = "warning/40",
			color = "warning",
		},
		[".tag-pill:danger"] = {
			background = "danger/12",
			border_color = "danger/40",
			color = "danger",
		},
		[".code-box"] = {
			background = "muted",
			border = true,
			border_color = "border",
			radius = 8,
			padding = { 10, 12 },
			font = "mono",
		},
		[".notice-ok"] = {
			background = "success/10",
			border = true,
			border_color = "success/40",
			radius = 8,
			padding = { 8, 12 },
			color = "success",
		},

		-- Centered setup / auth / certificate cards
		[".center-card"] = {
			background = "card",
			border = true,
			border_color = "border",
			radius = 14,
			padding = { 24, 24 },
			shadow = "0 4px 16px #00000014",
		},
		[".fingerprint-box"] = {
			background = "muted",
			border = true,
			border_color = "border",
			radius = 8,
			padding = { 10, 12 },
			font = "mono",
		},
		[".outdated-banner"] = {
			background = "warning/10",
			border = "bottom",
			border_color = "warning/40",
			padding = { 6, 16 },
			color = "warning",
		},
		[".error-box"] = {
			background = "danger/10",
			border = true,
			border_color = "danger/40",
			radius = 8,
			padding = { 8, 12 },
			color = "danger",
		},
	},
}
