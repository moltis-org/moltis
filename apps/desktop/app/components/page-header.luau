-- A standard workspace page header: optional leading icon, title, muted
-- subtitle, and right-aligned action buttons passed as positional children.
-- Designed to be upstreamable directly into Moonframe's component catalog.

type Props = {
	title: string,
	subtitle: string?,
	icon: string?,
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
	title = "Page Header",
	category = "Layout",
	icon = "layout-panel-top",
	description = "A workspace page header with an optional icon, title, muted subtitle, and right-aligned action buttons.",
	when = "Top of any full-page workspace view (settings, channels, agents, logs, monitoring) to keep page headers consistent.",
	props = {
		["title"] = "heading text",
		["subtitle"] = "short description under the heading",
		["icon"] = "optional Lucide icon beside the title",
		["..."] = "action buttons or controls placed on the right",
	},
	styles = {
		[".page-hdr"] = { gap = 12, padding = { 0, 0, 4, 0 } },
		[".page-hdr-icon"] = { color = "accent" },
	},
	example = {
		title = "Channels",
		subtitle = "Connect messaging bots and manage sender allowlists.",
		icon = "radio",
	},
	usage = [[local page_header = use "page-header"

page_header {
	title = "Channels",
	subtitle = "Connect messaging bots and manage sender allowlists.",
	icon = "radio",
	ui.button { "Add Channel", icon = "plus", variant = "primary", msg = "new" },
}
]],

	build = function(props: Props)
		local actions = positional(props)
		return ui.row {
			class = "page-hdr",
			align = "center",
			props.icon and ui.icon { name = props.icon :: any, size = "large", class = "page-hdr-icon" },
			ui.column {
				grow = true,
				gap = "none",
				ui.text { props.title, size = "title", weight = "semibold" },
				props.subtitle and ui.text { props.subtitle, size = "small", tone = "muted", wrap = true },
			},
			#actions > 0 and ui.row { gap = "small", align = "center", table.unpack(actions) },
		}
	end,
}
