-- A masked secret / API-key input with a built-in show/hide eye toggle.
-- Stateful component instance so the parent mod never has to track `revealed`.
-- Designed to be upstreamable directly into Moonframe's component catalog.

type Props = {
	id: string,
	value: string?,
	placeholder: string?,
	change: any,
	submit: any,
	disabled: boolean?,
	focus: boolean?,
}

type State = {
	revealed: boolean,
}

return component {
	title = "Secret Field",
	category = "Input",
	icon = "key-round",
	description = "A masked password or API-key input with an inline button to temporarily reveal or hide its value.",
	when = "Passwords, API keys, webhook secrets, and bot tokens where users occasionally want to verify what they pasted.",
	props = {
		["id"] = "unique instance id",
		["value"] = "current text value controlled by the parent mod",
		["placeholder"] = "placeholder hint when empty",
		["change"] = "message forwarded to the parent mod on edits (with `value`)",
		["submit"] = "optional message forwarded to the parent mod on Enter",
		["disabled"] = "disable editing",
		["focus"] = "focus the input on mount",
	},
	styles = {
		[".secret-field"] = { gap = 6 },
	},
	example = { id = "example", value = "", placeholder = "sk-…" },
	usage = [[local secret_field = use "secret-field"

secret_field {
	id = "api-key",
	value = state.api_key,
	placeholder = "mk_…",
	change = "api-key",
	submit = "save",
}
]],

	init = function(): State
		return { revealed = false }
	end,

	update = function(state: State, msg: any, props: Props)
		if msg == "toggle" then
			state.revealed = not state.revealed
			return state
		elseif type(msg) == "table" and msg.msg == "edit" and props.change ~= nil then
			local out = if type(props.change) == "table" then table.clone(props.change) else { msg = props.change }
			out.value = msg.value
			return state, { { to = "parent", msg = out } }
		elseif (msg == "enter" or (type(msg) == "table" and msg.msg == "enter")) and props.submit ~= nil then
			local out = if type(props.submit) == "table" then table.clone(props.submit) else { msg = props.submit }
			if type(msg) == "table" then
				out.value = msg.value
			end
			return state, { { to = "parent", msg = out } }
		end
		return nil
	end,

	build = function(props: Props, kept: any)
		local state: State = kept or { revealed = false }
		return ui.row {
			class = "secret-field",
			align = "center",
			grow = true,
			ui.input {
				id = props.id,
				value = props.value or "",
				placeholder = props.placeholder or "Secret…",
				secret = not state.revealed,
				mono = true,
				change = "edit",
				submit = if props.submit ~= nil then "enter" else nil,
				disabled = props.disabled,
				focus = props.focus,
				grow = true,
			},
			ui.button {
				icon = if state.revealed then "eye-off" else "eye",
				small = true,
				variant = "ghost",
				tooltip = if state.revealed then "Hide secret" else "Reveal secret",
				msg = "toggle",
			},
		}
	end,
}
