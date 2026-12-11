-- A semantic status or tag pill with an optional leading dot or icon.
-- Designed to be upstreamable directly into Moonframe's component catalog.

type Props = {
	label: string,
	tone: string?, -- "neutral" | "accent" | "success" | "warning" | "danger"
	icon: string?,
	dot: boolean?,
}

return component {
	title = "Status Pill",
	category = "Display",
	icon = "tag",
	description = "A compact rounded pill showing a semantic status or tag with an optional status dot or icon.",
	when = "Inline on rows, cards, or headers to label status (Connected, Paused, Error), transport, or capabilities.",
	props = {
		["label"] = "short text inside the pill",
		["tone"] = "\"neutral\" (default), \"accent\", \"success\", \"warning\", or \"danger\"",
		["icon"] = "optional small Lucide icon before the label",
		["dot"] = "show a colored indicator dot before the label",
	},
	styles = {
		[".status-pill"] = {
			background = "muted",
			border = true,
			border_color = "border",
			radius = 999,
			padding = { 1, 8 },
			gap = 5,
			color = "muted-foreground",
		},
		[".status-pill:accent"] = { background = "accent/12", border_color = "accent/40", color = "accent" },
		[".status-pill:success"] = { background = "success/12", border_color = "success/40", color = "success" },
		[".status-pill:warning"] = { background = "warning/12", border_color = "warning/40", color = "warning" },
		[".status-pill:danger"] = { background = "danger/12", border_color = "danger/40", color = "danger" },
		[".status-pill-dot"] = { radius = 999, background = "muted-foreground" },
		[".status-pill-dot:accent"] = { background = "accent" },
		[".status-pill-dot:success"] = { background = "success" },
		[".status-pill-dot:warning"] = { background = "warning" },
		[".status-pill-dot:danger"] = { background = "danger" },
	},
	example = { label = "Connected", tone = "success", dot = true },
	usage = [[local status_pill = use "status-pill"

status_pill { label = "Connected", tone = "success", dot = true }
]],

	build = function(props: Props)
		local tone = if props.tone and props.tone ~= "neutral" then props.tone else nil
		return ui.row {
			class = "status-pill",
			state = tone,
			align = "center",
			hug = true,
			props.dot and ui.column { class = "status-pill-dot", state = tone, width = 6, height = 6, shrink = false },
			props.icon and ui.icon { name = props.icon :: any, size = "small" },
			ui.text { props.label, size = "small", weight = "medium" },
		}
	end,
}
