-- OS-adaptive inset grouped settings container:
-- - macOS (FormStyle.grouped): uppercase muted label + warm card (radius 12) + hairline dividers
-- - Windows 11 (Fluent SettingsCard): title-case semibold label + crisp card (radius 6)
-- - Linux (AdwPreferencesGroup): title-case bold Adwaita label + rounded card (radius 12)

type Props = {
	title: string?,
	subtitle: string?,
	action: any,
	padded: boolean?,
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
	title = "Settings Group",
	category = "Layout",
	icon = "rows-3",
	description = "An OS-adaptive inset grouped settings card with section heading and automatic hairline dividers between rows.",
	when = "Grouping related settings rows or forms under a clear section heading.",
	props = {
		["title"] = "optional section label above the card",
		["subtitle"] = "optional muted helper line below the card",
		["action"] = "optional right-aligned button in the section header",
		["padded"] = "true to render padded form content without row dividers",
		["skin"] = "\"macos\" | \"windows\" | \"linux\"",
		["..."] = "rows (`settings-item`) or arbitrary child elements",
	},
	styles = {
		[".st-group"] = { gap = 6 },
		[".st-group-head"] = { padding = { 4, 4, 2, 4 }, gap = 8 },
		[".st-group-foot"] = { font_size = 12, color = "st-muted", padding = { 2, 6, 0, 6 } },
	},
	example = {
		title = "Service",
		ui.text { "Example row" },
	},

	build = function(props: Props)
		local skin = props.skin or "macos"
		local pfx = skin_prefix(skin)
		local is_mac = skin == "macos"
		local is_win = skin == "windows"
		local radius = if is_win then 6 else 12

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
						style = { padding = if is_win then { 0, 0 } else { 0, 16 } },
						ui.row { grow = true, height = 1, style = { background = pfx .. "-divider" } },
					})
				end
				table.insert(body_children, child)
			end
		end

		local heading_style: { [string]: any } = if is_mac
			then { case = "upper", font_size = 11, weight = "semibold", color = "st-muted" }
			elseif is_win then { case = "none", font_size = 13, weight = "semibold", color = "st-ink" }
			else { case = "none", font_size = 13, weight = "bold", color = "st-ink" }

		local card_style: { [string]: any } = if props.padded
			then {
				background = pfx .. "-card",
				border = true,
				border_color = pfx .. "-border",
				radius = radius,
				padding = { 16, 18 },
				gap = 12,
			}
			else {
				background = pfx .. "-card",
				border = true,
				border_color = pfx .. "-border",
				radius = radius,
				gap = 0,
				clip = true,
			}

		return ui.column {
			class = "st-group",
			shrink = false,
			(props.title or props.action) and ui.row {
				class = "st-group-head",
				align = "center",
				props.title and ui.text { props.title, style = heading_style },
				ui.spacer(),
				props.action,
			},
			ui.column {
				shrink = false,
				style = card_style,
				table.unpack(body_children),
			},
			props.subtitle and ui.text { props.subtitle, class = "st-group-foot", wrap = true },
		}
	end,
}
