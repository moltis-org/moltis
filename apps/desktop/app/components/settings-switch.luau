-- Local OS-adaptive toggle switch for settings rows. Lives in app/components
-- so pages tested without the external Moonframe toolbox resolve cleanly.

type Props = {
	on: boolean?,
	msg: any,
	disabled: boolean?,
	skin: string?,
	to: string?,
}

return component {
	title = "Settings Switch",
	category = "Forms",
	icon = "power",
	description = "An OS-adaptive pill toggle switch for settings rows.",
	when = "On/off toggles inside settings pages.",
	props = {
		["on"] = "true when enabled",
		["msg"] = "message sent when clicked",
		["disabled"] = "true to disable interaction",
		["skin"] = "\"macos\" | \"windows\" | \"linux\"",
		["to"] = "optional target mod",
	},
	styles = {
		[".st-sw-track"] = { background = "muted-foreground/30", radius = 999, padding = 2 },
		[".st-sw-knob"] = { background = "#ffffff", radius = 999, shadow = "0 1px 2px #00000040" },
		[".st-sw-disabled"] = { opacity = 0.5 },
	},
	example = { on = true, msg = "toggle" },

	build = function(props: Props)
		local skin = props.skin or "macos"
		local on_bg = if skin == "windows" then "st-win-accent" elseif skin == "linux" then "st-lin-accent" else "accent"
		local active = props.on == true
		return ui.row {
			class = if props.disabled then { "st-sw-track", "st-sw-disabled" } else "st-sw-track",
			width = 34,
			height = 20,
			shrink = false,
			align = "center",
			justify = if active then "end" else "start",
			selected = active,
			msg = if props.disabled then nil else props.msg,
			to = props.to,
			style = if active then { background = on_bg } else nil,
			ui.row { class = "st-sw-knob", width = 16, height = 16, shrink = false },
		}
	end,
}
