-- OS-adaptive accent-tinted callout / action banner (macOS lavender-tinted
-- banner, Windows Fluent info bar, Linux Adwaita blue callout).

type Props = {
	title: string,
	description: string?,
	icon: string?,
	tone: string?, -- "accent" (default) | "warning" | "success"
	skin: string?,
	actions: { any }?,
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
	title = "Settings Callout",
	category = "Feedback",
	icon = "sparkles",
	description = "An OS-adaptive tinted callout card for high-value actions such as device pairing, demo mode, or minted credentials.",
	when = "Highlighting a primary action banner inside a settings page.",
	props = {
		["title"] = "bold callout heading",
		["description"] = "concise explanation",
		["icon"] = "optional leading Lucide icon",
		["tone"] = "\"accent\" (default), \"warning\", or \"success\"",
		["skin"] = "\"macos\" | \"windows\" | \"linux\"",
		["actions"] = "optional right-aligned action buttons",
		["..."] = "optional extra content rendered below the header row",
	},
	styles = {
		[".st-callout"] = { padding = { 14, 16 }, gap = 12 },
		[".st-callout-title"] = { font_size = 13.5, weight = "semibold", color = "st-ink" },
		[".st-callout-desc"] = { font_size = 12.5, color = "st-muted" },
	},
	example = {
		title = "Sheprd Relay",
		description = "Pair a phone or tablet for encrypted remote chat.",
		icon = "smartphone",
	},

	build = function(props: Props)
		local extra = positional(props)
		local skin = props.skin or "macos"
		local pfx = skin_prefix(skin)
		local tone = props.tone or "accent"
		local actions = props.actions or {}

		local bg = if tone == "warning"
			then "warning/10"
			elseif tone == "success" then "success/10"
			else pfx .. "-callout"
		local border_c = if tone == "warning"
			then "warning/35"
			elseif tone == "success" then "success/35"
			else pfx .. "-callout-border"
		local icon_c = if tone == "warning"
			then "warning"
			elseif tone == "success" then "success"
			elseif skin == "windows" then "st-win-accent"
			elseif skin == "linux" then "st-lin-accent"
			else "st-mac-active-ink"

		return ui.column {
			class = "st-callout",
			shrink = false,
			style = {
				background = bg,
				border = true,
				border_color = border_c,
				radius = if skin == "windows" then 6 else 12,
			},
			ui.row {
				align = "center",
				gap = "normal",
				props.icon and ui.icon { name = props.icon :: any, style = { font_size = 20, color = icon_c } },
				ui.column {
					grow = true,
					style = { gap = 2 },
					ui.text { props.title, class = "st-callout-title" },
					props.description and ui.text { props.description, class = "st-callout-desc", wrap = true },
				},
				#actions > 0 and ui.row { gap = "small", align = "center", shrink = false, table.unpack(actions) },
			},
			#extra > 0 and ui.column { gap = "small", table.unpack(extra) },
		}
	end,
}
