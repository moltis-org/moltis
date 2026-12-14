-- A clean row inside a `settings-group`: optional leading icon, medium-weight
-- title + optional badge + muted subtitle on the left, and right-aligned
-- controls (switch, segmented, button, input, pill) passed as positional children.

type Props = {
	title: string,
	description: string?,
	icon: string?,
	badge: any,
	disabled: boolean?,
	stacked: boolean?,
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
	title = "Settings Item",
	category = "Forms",
	icon = "sliders-horizontal",
	description = "One setting row inside a `settings-group`: title, optional badge and muted description on the left, controls on the right.",
	when = "Rows inside `settings-group` cards for toggles, pickers, actions, and status readouts.",
	props = {
		["title"] = "setting name",
		["description"] = "optional muted explanation below the title",
		["icon"] = "optional leading Lucide icon",
		["badge"] = "optional element placed next to the title",
		["disabled"] = "dim the row when inactive",
		["stacked"] = "place controls underneath the text instead of to the right",
		["..."] = "right-aligned controls (switch, segmented, button, input)",
	},
	styles = {
		[".st-item"] = { padding = { 12, 16 }, gap = 14 },
		[".st-item-disabled"] = { opacity = 0.55 },
		[".st-item-title"] = { font_size = 13.5, weight = "medium", color = "st-ink" },
		[".st-item-desc"] = { font_size = 12, color = "st-muted" },
		[".st-item-icon"] = { color = "st-muted" },
	},
	example = {
		title = "GraphQL Endpoint",
		description = "Expose /graphql API on the Moltis daemon.",
	},

	build = function(props: Props)
		local controls = positional(props)
		local classes = if props.disabled then { "st-item", "st-item-disabled" } else { "st-item" }
		local text_block = ui.column {
			grow = true,
			style = { gap = 2 },
			ui.row {
				align = "center",
				gap = "small",
				ui.text { props.title, class = "st-item-title" },
				props.badge,
			},
			props.description and ui.text { props.description, class = "st-item-desc", wrap = true },
		}

		if props.stacked then
			return ui.column {
				class = classes,
				shrink = false,
				ui.row {
					align = "center",
					gap = "normal",
					props.icon and ui.icon { name = props.icon :: any, class = "st-item-icon", size = "normal" },
					text_block,
				},
				#controls > 0 and ui.row { gap = "small", align = "center", wrap = true, table.unpack(controls) },
			}
		end

		return ui.row {
			class = classes,
			align = "center",
			shrink = false,
			props.icon and ui.icon { name = props.icon :: any, class = "st-item-icon", size = "normal" },
			text_block,
			#controls > 0 and ui.row { gap = "small", align = "center", shrink = false, table.unpack(controls) },
		}
	end,
}
