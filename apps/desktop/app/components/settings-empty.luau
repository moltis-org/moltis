-- OS-adaptive centered empty state card for settings lists & tables.

type Props = {
	icon: string?,
	title: string,
	description: string?,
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
	title = "Settings Empty",
	category = "Feedback",
	icon = "inbox",
	description = "A calm, OS-adaptive centered empty-state card with an icon badge, title, guidance text, and optional CTA.",
	when = "Whenever a settings list or audit log has no items yet.",
	props = {
		["icon"] = "Lucide icon name (default inbox)",
		["title"] = "short empty state title",
		["description"] = "optional muted guidance line",
		["skin"] = "\"macos\" | \"windows\" | \"linux\"",
		["..."] = "optional action buttons",
	},
	styles = {
		[".st-empty"] = { padding = { 28, 24 }, gap = 8 },
		[".st-empty-badge"] = { background = "muted", radius = 12, color = "st-muted" },
		[".st-empty-title"] = { font_size = 13.5, weight = "semibold", color = "st-ink" },
		[".st-empty-desc"] = { font_size = 12.5, color = "st-muted" },
	},
	example = {
		icon = "shield-check",
		title = "No network audit entries recorded",
		description = "Outbound sandbox requests will appear here as agents browse the web.",
	},

	build = function(props: Props)
		local actions = positional(props)
		local skin = props.skin or "macos"
		local pfx = skin_prefix(skin)
		return ui.column {
			class = "st-empty",
			align = "center",
			justify = "center",
			shrink = false,
			style = {
				background = pfx .. "-card",
				border = true,
				border_color = pfx .. "-border",
				radius = if skin == "windows" then 6 else 12,
			},
			ui.row {
				class = "st-empty-badge",
				width = 38,
				height = 38,
				align = "center",
				justify = "center",
				style = { radius = if skin == "windows" then 6 else 12 },
				ui.icon { name = (props.icon or "inbox") :: any, style = { font_size = 18 } },
			},
			ui.text { props.title, class = "st-empty-title" },
			props.description and ui.text { props.description, class = "st-empty-desc", wrap = true },
			#actions > 0 and ui.row { gap = "small", style = { padding = { top = 6 } }, table.unpack(actions) },
		}
	end,
}
