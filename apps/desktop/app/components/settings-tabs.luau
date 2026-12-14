-- Local OS-adaptive segmented tab bar for settings pages. Lives in app/components
-- so pages tested without the external Moonframe toolbox (e.g. catalog_tests)
-- resolve cleanly while matching macOS, Windows 11, and Linux styles.

type Option = {
	id: string,
	label: string,
	msg: any,
	to: string?,
}

type Props = {
	selected: string?,
	options: { Option },
	skin: string?,
	to: string?,
}

local function skin_prefix(skin: string?): string
	if skin == "windows" then
		return "st-win"
	elseif skin == "linux" then
		return "st-lin"
	end
	return "st-mac"
end

return component {
	title = "Settings Tabs",
	category = "Navigation",
	icon = "columns-2",
	description = "A compact segmented tab strip that adapts to macOS, Windows 11, and Linux settings styles.",
	when = "Switching views inside a settings page (e.g. Providers / Models / Local Models).",
	props = {
		["selected"] = "id of the active option",
		["options"] = "list of { id, label, msg, to? }",
		["skin"] = "\"macos\" | \"windows\" | \"linux\"",
		["to"] = "optional default target mod",
	},
	styles = {
		[".st-tabs"] = { padding = 3, gap = 2 },
		[".st-tab-btn"] = { padding = { 4, 11 }, color = "st-muted" },
		[".st-tab-btn:selected"] = { color = "st-ink", shadow = "0 1px 2px #00000014" },
	},
	example = {
		selected = "providers",
		options = {
			{ id = "providers", label = "Providers (4)", msg = { tab = "providers" } },
			{ id = "models", label = "Models (12)", msg = { tab = "models" } },
		},
	},

	build = function(props: Props)
		local skin = props.skin or "macos"
		local pfx = skin_prefix(skin)
		local is_win = skin == "windows"
		local outer_radius = if is_win then 6 else 9
		local inner_radius = if is_win then 4 else 7
		local buttons: { any } = {}
		for _, opt in ipairs(props.options or {}) do
			local active = opt.id == props.selected
			table.insert(buttons, ui.row {
				key = "tab_" .. opt.id,
				class = "st-tab-btn",
				selected = active,
				align = "center",
				shrink = false,
				msg = opt.msg,
				to = opt.to or props.to,
				style = {
					radius = inner_radius,
					background = if active then pfx .. "-card" else "#00000000",
				},
				ui.text {
					opt.label,
					style = { font_size = 12.5, color = if active then "st-ink" else "st-muted" },
					weight = if active then "semibold" else "normal",
				},
			})
		end
		return ui.row {
			class = "st-tabs",
			align = "center",
			hug = true,
			shrink = false,
			style = {
				background = pfx .. "-hero",
				border = true,
				border_color = pfx .. "-border",
				radius = outer_radius,
			},
			table.unpack(buttons),
		}
	end,
}
