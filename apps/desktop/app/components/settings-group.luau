-- Inset grouped settings container (macOS FormStyle.grouped / WinUI SettingsCard
-- / Libadwaita AdwPreferencesGroup): uppercase section label above a clean
-- rounded card that inserts hairline dividers between its rows automatically.

type Props = {
	title: string?,
	subtitle: string?,
	action: any,
	padded: boolean?,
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
	title = "Settings Group",
	category = "Layout",
	icon = "rows-3",
	description = "An inset grouped settings card with an optional uppercase heading and automatic hairline dividers between rows.",
	when = "Grouping related settings rows or forms under a clear section heading (e.g. APPEARANCE, SERVICE, CONNECTION).",
	props = {
		["title"] = "optional uppercase section label above the card",
		["subtitle"] = "optional muted helper line below the card",
		["action"] = "optional right-aligned button in the section header",
		["padded"] = "true to render padded form content without row dividers",
		["..."] = "rows (`settings-item`) or arbitrary child elements",
	},
	styles = {
		[".st-group"] = { gap = 6 },
		[".st-group-head"] = { padding = { 4, 4, 2, 4 }, gap = 8 },
		[".st-group-label"] = {
			case = "upper",
			font_size = 11,
			weight = "semibold",
			color = "st-muted",
		},
		[".st-group-card"] = {
			background = "st-mac-card",
			border = true,
			border_color = "st-mac-border",
			radius = 12,
			gap = 0,
			clip = true,
		},
		[".st-group-card-padded"] = {
			background = "st-mac-card",
			border = true,
			border_color = "st-mac-border",
			radius = 12,
			padding = { 16, 18 },
			gap = 12,
		},
		[".st-group-divider"] = {
			background = "st-mac-divider",
		},
		[".st-group-foot"] = {
			font_size = 12,
			color = "st-muted",
			padding = { 2, 6, 0, 6 },
		},
	},
	example = {
		title = "Service",
		ui.text { "Example row" },
	},

	build = function(props: Props)
		local children = positional(props)
		local body_children: { any } = {}
		if props.padded then
			body_children = children
		else
			for idx, child in children do
				if idx > 1 then
					table.insert(body_children, ui.row {
						height = 1,
						shrink = false,
						style = { padding = { 0, 16 } },
						ui.row { class = "st-group-divider", grow = true, height = 1 },
					})
				end
				table.insert(body_children, child)
			end
		end

		return ui.column {
			class = "st-group",
			shrink = false,
			(props.title or props.action) and ui.row {
				class = "st-group-head",
				align = "center",
				props.title and ui.text { props.title, class = "st-group-label" },
				ui.spacer(),
				props.action,
			},
			ui.column {
				class = if props.padded then "st-group-card-padded" else "st-group-card",
				shrink = false,
				table.unpack(body_children),
			},
			props.subtitle and ui.text { props.subtitle, class = "st-group-foot", wrap = true },
		}
	end,
}
