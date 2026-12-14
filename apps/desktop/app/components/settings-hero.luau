-- Sheprd-inspired Hero Intro Card for settings pages: large colored icon tile
-- (macOS System Settings squircle with subtle sheen), bold title, concise
-- description, and optional right-aligned action buttons.

type Props = {
	title: string,
	description: string?,
	icon: string,
	color: string?,
	gradient: string?,
	[number]: any,
}

local function positional(props: any): { any }
	local keys: { number } = {}
	for key, child in props do
		if type(key) == "number" and child then
			table.insert(keys, key)
		end
	end
	table.sort(keys)
	local out: { any } = {}
	for _, key in keys do
		table.insert(out, props[key])
	end
	return out
end

return component {
	title = "Settings Hero",
	category = "Layout",
	icon = "sparkles",
	description = "A settings page intro card with a colored icon tile, bold heading, description, and optional actions.",
	when = "Top of each settings page inside the native Settings window.",
	props = {
		["title"] = "page heading text",
		["description"] = "concise explanation of what this page controls",
		["icon"] = "Lucide icon name drawn inside the colored badge",
		["color"] = "solid fallback color for the icon badge (default #6366f1)",
		["gradient"] = "optional linear gradient for the icon badge",
		["..."] = "optional right-aligned action buttons",
	},
	styles = {
		[".st-hero"] = {
			background = "st-mac-hero",
			border = true,
			border_color = "st-mac-border",
			radius = 13,
			padding = { 16, 18 },
			gap = 15,
		},
		[".st-hero-tile"] = {
			radius = 11,
			shadow = "0 2px 6px #00000018",
		},
		[".st-hero-title"] = {
			font_size = 16,
			weight = "semibold",
			color = "st-ink",
		},
		[".st-hero-desc"] = {
			font_size = 13,
			color = "st-muted",
		},
	},
	example = {
		title = "Network Audit",
		description = "Outbound sandbox proxy audit trail showing allowed and blocked domains.",
		icon = "shield-check",
		color = "#e11d48",
	},

	build = function(props: Props)
		local actions = positional(props)
		local bg = props.color or "#6366f1"
		local tile_style: { [string]: any } = { background = bg }
		if props.gradient then
			tile_style.gradient = props.gradient
		end
		return ui.row {
			class = "st-hero",
			align = "center",
			shrink = false,
			ui.row {
				class = "st-hero-tile",
				width = 44,
				height = 44,
				shrink = false,
				align = "center",
				justify = "center",
				style = tile_style,
				ui.icon { name = props.icon :: any, style = { font_size = 22, color = "#ffffff" } },
			},
			ui.column {
				grow = true,
				style = { gap = 3 },
				ui.text { props.title, class = "st-hero-title" },
				props.description and ui.text { props.description, class = "st-hero-desc", wrap = true },
			},
			#actions > 0 and ui.row { gap = "small", align = "center", shrink = false, table.unpack(actions) },
		}
	end,
}
