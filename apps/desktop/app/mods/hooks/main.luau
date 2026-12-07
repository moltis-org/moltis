-- Hooks workspace: inspect, enable/disable, reload, and create Moltis
-- lifecycle hooks (shell commands triggered on gateway/agent events).

type State = {
	loading: boolean,
	hooks: { any },
	show_form: boolean,
	form_name: string,
	form_desc: string,
	form_events: string,
	form_command: string,
	form_priority: string,
	saving: boolean,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function split_csv(text: string): { string }
	local out: { string } = {}
	for part in string.gmatch(text, "[^,]+") do
		local trimmed = string.gsub(part, "^%s*(.-)%s*$", "%1")
		if trimmed ~= "" then
			table.insert(out, trimmed)
		end
	end
	return out
end

return mod {
	title = "Hooks",
	subscribe = { "provider/moltis" },

	init = function(): State
		return {
			loading = false,
			hooks = {},
			show_form = false,
			form_name = "",
			form_desc = "",
			form_events = "BeforeToolCall",
			form_command = "",
			form_priority = "100",
			saving = false,
			notice = nil,
			error = nil,
		}
	end,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, { rpc("hooks.list", {}, "hk-list") }
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and msg.value.connected and #state.hooks == 0 and not state.loading then
				state.loading = true
				return state, { rpc("hooks.list", {}, "hk-list") }
			end
		elseif msg == "reload" then
			return state, { rpc("hooks.reload", {}, "hk-mutated") }
		elseif msg == "toggle-form" then
			state.show_form = not state.show_form
			state.error = nil
		elseif type(msg) == "table" and msg.msg == "form-name" then
			state.form_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-desc" then
			state.form_desc = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-events" then
			state.form_events = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-cmd" then
			state.form_command = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-priority" then
			state.form_priority = msg.value or ""
		elseif msg == "save-hook" then
			if state.form_name == "" or state.form_command == "" then
				state.error = "Hook name and command are required"
				return state
			end
			state.saving = true
			state.error = nil
			return state, {
				rpc("hooks.save", {
					name = state.form_name,
					description = if state.form_desc ~= "" then state.form_desc else nil,
					events = split_csv(state.form_events),
					command = state.form_command,
					priority = tonumber(state.form_priority) or 100,
				}, "hk-saved"),
			}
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
				state.form_desc = ""
				state.form_command = ""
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
				ui.button { if state.show_form then "Close Form" else "New Hook", icon = "plus", variant = "primary", msg = "toggle-form" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				class = "page-form",
				ui.text { "Create Lifecycle Hook", weight = "semibold" },
				ui.row {
					gap = "small",
					ui.input { id = "hk-name", value = state.form_name, placeholder = "Hook slug (e.g. audit-exec)", change = "form-name", grow = true },
					ui.input { id = "hk-prio", value = state.form_priority, placeholder = "Priority (100)", change = "form-priority", width = 120 },
				},
				ui.input { id = "hk-desc", value = state.form_desc, placeholder = "Description (optional)", change = "form-desc" },
				ui.input { id = "hk-events", value = state.form_events, placeholder = "Comma-separated events (e.g. BeforeToolCall, AfterToolCall)", change = "form-events" },
				ui.input { id = "hk-cmd", value = state.form_command, placeholder = "Shell command to run", change = "form-cmd" },
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Hook", icon = "check", variant = "primary", disabled = state.saving, msg = "save-hook" },
					ui.button { "Cancel", variant = "outline", msg = "toggle-form" },
				},
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or ui.text { if state.loading then "Loading hooks…" else "No lifecycle hooks discovered yet.", size = "small", tone = "muted" },
		}
	end,
}
