-- Hooks workspace: inspect, enable/disable, reload, and edit Moltis
-- lifecycle hooks (shell commands triggered on gateway/agent events).

local settings_switch = use "settings-switch"
local status_pill = use "status-pill"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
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
		elseif type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				local skin_override = state.skin_override
				state = initial_state()
				state.skin_override = skin_override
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
				local on = 0
				for _, h in state.hooks do
					if type(h) == "table" and h.enabled ~= false then
						on += 1
					end
				end
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "hooks",
								active = on > 0,
								badge = if on > 0 then `{on} on` else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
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
		local skin = if state.skin_override == "macos" or state.skin_override == "windows" or state.skin_override == "linux"
			then state.skin_override
			elseif app.window and app.window.platform == "windows" then "windows"
			elseif app.window and app.window.platform == "linux" then "linux"
			else "macos"
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				scroll = true,
				settings_hero {
					title = "Hooks",
					description = "Lifecycle event hooks that inspect, modify, or react to tool calls and messages.",
					icon = "wrench",
					color = "#7c3aed",
					gradient = "180deg, #8b5cf6, #6d28d9",
					skin = skin,
				},
				settings_empty {
					icon = "wrench",
					skin = skin,
					title = "Connect to manage lifecycle hooks",
					description = "Discovered project, user, and bundled hooks will appear here once connected.",
				},
			}
		end

		local rows: { any } = {}
		for _, hk in state.hooks do
			local enabled = hk.enabled ~= false
			local events_str = if type(hk.events) == "table" then table.concat(hk.events, ", ") else ""
			local desc_parts: { string } = {}
			if hk.description and hk.description ~= "" then table.insert(desc_parts, hk.description) end
			if events_str ~= "" then table.insert(desc_parts, "Events: " .. events_str) end
			if hk.command and hk.command ~= "" then table.insert(desc_parts, hk.command) end
			table.insert(rows, settings_item {
				title = hk.name or "hook",
				description = if #desc_parts > 0 then table.concat(desc_parts, " · ") else nil,
				icon = "wrench",
				badge = hk.source and status_pill { label = hk.source },
				has_hook_file(hk) and ui.button { "Edit", small = true, variant = "outline", msg = { edit_hook = hk } },
				settings_switch { on = enabled, skin = skin, msg = { toggle_hook = hk.name, enabled = not enabled } },
			})
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Hooks",
				description = "Lifecycle event hooks that inspect, modify, or react to tool calls and messages.",
				icon = "wrench",
				color = "#7c3aed",
				gradient = "180deg, #8b5cf6, #6d28d9",
				skin = skin,
				ui.button { "Reload", icon = "refresh-cw", small = true, variant = "outline", msg = "reload" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and settings_group {
				title = state.form_name .. " / HOOK.md",
				padded = true,
				skin = skin,
				ui.input { id = "hk-content", value = state.content, multiline = true, mono = true, rows = 8, change = "edit-content" },
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Hook", icon = "check", small = true, variant = "primary", disabled = state.saving, msg = "save-hook" },
					ui.button { "Cancel", small = true, variant = "outline", msg = "cancel" },
				},
			},
			#rows > 0 and settings_group { title = `Discovered Hooks ({#rows})`, skin = skin, table.unpack(rows) }
				or settings_empty {
					icon = "wrench",
					skin = skin,
					title = if state.loading then "Loading hooks…" else "No lifecycle hooks discovered yet",
					description = "Add HOOK.md scripts in your workspace or user directory to intercept gateway events.",
				},
		}
	end,
}
