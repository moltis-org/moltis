-- Accent-tinted callout / action banner inspired by Sheprd's "Pair device" card:
-- leading icon, title, wrapped description, optional extra body content, and
-- right-aligned action buttons.

type Props = {
	title: string,
	description: string?,
	icon: string?,
	tone: string?, -- "accent" (default) | "warning" | "success"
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

return component {
	title = "Settings Callout",
	category = "Feedback",
	icon = "sparkles",
	description = "A tinted callout card for high-value actions such as device pairing, demo mode, or minted credentials.",
	when = "Highlighting a primary action banner inside a settings page.",
	props = {
		["title"] = "bold callout heading",
		["description"] = "concise explanation",
		["icon"] = "optional leading Lucide icon",
		["tone"] = "\"accent\" (default), \"warning\", or \"success\"",
		["actions"] = "optional right-aligned action buttons",
		["..."] = "optional extra content rendered below the header row (e.g. QR code or key box)",
	},
	styles = {
		[".st-callout"] = {
			background = "st-mac-callout",
			border = true,
			border_color = "st-mac-callout-border",
			radius = 12,
			padding = { 14, 16 },
			gap = 12,
		},
		[".st-callout:warning"] = {
			background = "warning/10",
			border_color = "warning/35",
		},
		[".st-callout:success"] = {
			background = "success/10",
			border_color = "success/35",
		},
		[".st-callout-icon"] = { color = "st-mac-active-ink" },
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
		local tone = if props.tone and props.tone ~= "accent" then props.tone else nil
		local actions = props.actions or {}
		return ui.column {
			class = "st-callout",
			state = tone,
			shrink = false,
			ui.row {
				align = "center",
				gap = "normal",
				props.icon and ui.icon { name = props.icon :: any, class = "st-callout-icon", style = { font_size = 20 } },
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
