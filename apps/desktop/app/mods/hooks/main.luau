-- Hooks workspace: inspect, enable/disable, reload, and edit Moltis
-- lifecycle hooks (shell commands triggered on gateway/agent events).

type State = {
	generation: number?,
	loading: boolean,
	hooks: { any },
	show_form: boolean,
	form_name: string,
	content: string,
	saving: boolean,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function has_hook_file(hook: any): boolean
	return hook.source == "project" or hook.source == "user" or hook.source == "bundled"
end

local function initial_state(): State
	return {
		loading = false,
		hooks = {},
		show_form = false,
		form_name = "",
		content = "",
		saving = false,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Hooks",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, { rpc("hooks.list", {}, "hk-list") }
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				state = initial_state()
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and #state.hooks == 0 and not state.loading then
				state.loading = true
				return state, { rpc("hooks.list", {}, "hk-list") }
			end
		elseif msg == "reload" then
			return state, { rpc("hooks.reload", {}, "hk-mutated") }
		elseif type(msg) == "table" and msg.edit_hook and has_hook_file(msg.edit_hook) then
			state.form_name = msg.edit_hook.name
			state.content = msg.edit_hook.body or ""
			state.show_form = true
			state.error = nil
		elseif msg == "cancel" then
			state.show_form = false
		elseif type(msg) == "table" and msg.msg == "edit-content" then
			state.content = msg.value or ""
		elseif msg == "save-hook" then
			state.saving = true
			return state, { rpc("hooks.save", { name = state.form_name, content = state.content }, "hk-saved") }
		elseif type(msg) == "table" and msg.toggle_hook then
			local method = if msg.enabled then "hooks.enable" else "hooks.disable"
			return state, { rpc(method, { name = msg.toggle_hook }, "hk-mutated") }
		elseif type(msg) == "table" and msg.reply == "hk-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.hooks = msg.data.hooks or msg.data
			elseif not msg.ok then
				state.error = msg.error or "Failed to load hooks"
			end
		elseif type(msg) == "table" and msg.reply == "hk-saved" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.form_name = ""
				state.content = ""
				state.notice = "Hook saved"
				return state, { rpc("hooks.list", {}, "hk-list") }
			else
				state.error = msg.error or "Failed to save hook"
			end
		elseif type(msg) == "table" and msg.reply == "hk-mutated" then
			if msg.ok then
				state.notice = "Hooks updated"
				return state, { rpc("hooks.list", {}, "hk-list") }
			else
				state.error = msg.error or "Hook action failed"
			end
		end
	end,

	view = function(state: State, app: any)
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				align = "center",
				justify = "center",
				ui.text { "Connect to a Moltis daemon to manage hooks.", tone = "muted" },
			}
		end

		local cards: { any } = {}
		for _, hk in state.hooks do
			local enabled = hk.enabled ~= false
			local events_str = if type(hk.events) == "table" then table.concat(hk.events, ", ") else ""
			table.insert(cards, ui.row {
				key = hk.name or "",
				class = "page-card",
				align = "center",
				gap = "small",
				ui.icon { name = "wrench", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { hk.name or "hook", weight = "semibold" },
						ui.row { class = "tag-pill", state = if enabled then "success" else "warning", ui.text { if enabled then "Enabled" else "Disabled", size = "small" } },
						events_str ~= "" and ui.row { class = "tag-pill", ui.text { events_str, size = "small" } },
						hk.source and ui.row { class = "tag-pill", ui.text { hk.source, size = "small" } },
					},
					hk.description and ui.text { hk.description, size = "small", tone = "muted", wrap = true },
					hk.command and ui.text { hk.command, size = "small", tone = "muted", truncate = true },
				},
				has_hook_file(hk) and ui.button { "Edit", small = true, variant = "outline", msg = { edit_hook = hk } },
				ui.button {
					if enabled then "Disable" else "Enable",
					small = true,
					variant = if enabled then "outline" else "primary",
					msg = { toggle_hook = hk.name, enabled = not enabled },
				},
			})
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			ui.row {
				align = "center",
				gap = "small",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { "Hooks", size = "title", weight = "semibold" },
					ui.text { "Lifecycle event hooks that inspect, modify, or react to tool calls and messages.", size = "small", tone = "muted" },
				},
				ui.button { "Reload", icon = "refresh-cw", variant = "outline", msg = "reload" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				class = "page-form",
				ui.text { state.form_name .. " / HOOK.md", weight = "semibold" },
				ui.input { id = "hk-content", value = state.content, multiline = true, rows = 8, change = "edit-content" },
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Hook", icon = "check", variant = "primary", disabled = state.saving, msg = "save-hook" },
					ui.button { "Cancel", variant = "outline", msg = "cancel" },
				},
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or ui.text { if state.loading then "Loading hooks…" else "No lifecycle hooks discovered yet.", size = "small", tone = "muted" },
		}
	end,
}
