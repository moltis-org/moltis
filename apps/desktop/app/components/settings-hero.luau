-- OS-adaptive Hero Intro Card for settings pages:
-- - macOS: warm soft card with colorful gradient squircle icon tile
-- - Windows 11 (Fluent): crisp white/dark card (radius 8) with accent-tinted glyph tile
-- - Linux (Libadwaita): crisp Adwaita card (radius 12) with clean rounded symbolic badge

type Props = {
	title: string,
	description: string?,
	icon: string,
	color: string?,
	gradient: string?,
	skin: string?,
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

local function skin_prefix(skin: string): string
	if skin == "windows" then
		return "st-win"
	elseif skin == "linux" then
		return "st-lin"
	end
	return "st-mac"
end

return component {
	title = "Settings Hero",
	category = "Layout",
	icon = "sparkles",
	description = "An OS-adaptive settings page intro card with an icon badge, bold heading, description, and optional actions.",
	when = "Top of each settings page inside the native Settings window.",
	props = {
		["title"] = "page heading text",
		["description"] = "concise explanation of what this page controls",
		["icon"] = "Lucide icon name drawn inside the badge",
		["color"] = "solid color for the macOS icon tile (default #6366f1)",
		["gradient"] = "optional linear gradient for the macOS icon tile",
		["skin"] = "\"macos\" | \"windows\" | \"linux\"",
		["..."] = "optional right-aligned action buttons",
	},
	styles = {
		[".st-hero"] = { padding = { 16, 18 }, gap = 15 },
		[".st-hero-title"] = { font_size = 16, weight = "semibold", color = "st-ink" },
		[".st-hero-desc"] = { font_size = 13, color = "st-muted" },
	},
	example = {
		title = "Network Audit",
		description = "Outbound sandbox proxy audit trail showing allowed and blocked domains.",
		icon = "shield-check",
		color = "#e11d48",
	},

	build = function(props: Props)
		local actions = positional(props)
		local skin = props.skin or "macos"
		local pfx = skin_prefix(skin)
		local is_mac = skin == "macos"
		local is_win = skin == "windows"

		local tile: any
		if is_mac then
			local bg = props.color or "#6366f1"
			local tile_style: { [string]: any } = { background = bg, radius = 11, shadow = "0 2px 6px #00000018" }
			if props.gradient then
				tile_style.gradient = props.gradient
			end
			tile = ui.row {
				width = 44,
				height = 44,
				shrink = false,
				align = "center",
				justify = "center",
				style = tile_style,
				ui.icon { name = props.icon :: any, style = { font_size = 22, color = "#ffffff" } },
			}
		elseif is_win then
			tile = ui.row {
				width = 40,
				height = 40,
				shrink = false,
				align = "center",
				justify = "center",
				style = {
					background = "st-win-callout",
					border = true,
					border_color = "st-win-callout-border",
					radius = 8,
				},
				ui.icon { name = props.icon :: any, style = { font_size = 20, color = "st-win-accent" } },
			}
		else
			tile = ui.row {
				width = 42,
				height = 42,
				shrink = false,
				align = "center",
				justify = "center",
				style = {
					background = "st-lin-callout",
					radius = 999,
				},
				ui.icon { name = props.icon :: any, style = { font_size = 20, color = "st-lin-accent" } },
			}
		end

		return ui.row {
			class = "st-hero",
			align = "center",
			shrink = false,
			style = {
				background = pfx .. "-hero",
				border = true,
				border_color = pfx .. "-border",
				radius = if is_win then 8 else 13,
			},
			tile,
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
