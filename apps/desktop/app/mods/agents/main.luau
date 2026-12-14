-- Agents workspace: manage Moltis agent personas, edit workspace prompt files
-- (SOUL.md, AGENTS.md, IDENTITY.md, TOOLS.md, MEMORY.md) with live Markdown
-- preview, browse presets & modes, and inspect external ACP coding agents.

local markdown = use "markdown"
local settings_tabs = use "settings-tabs"
local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	tab: string,
	loading: boolean,
	agents: { any },
	default_id: string,
	presets: { any },
	modes: { any },
	external_agents: { any },
	-- Create / Edit agent form
	show_form: boolean,
	editing_id: string?,
	form_id: string,
	form_name: string,
	form_emoji: string,
	form_theme: string,
	form_soul: string,
	saving: boolean,
	-- Workspace file editor
	files_agent: string,
	files: { any },
	selected_file: string?,
	file_content: string,
	file_revision: number,
	file_ready: boolean,
	file_creating: boolean,
	file_saving: boolean,
	file_preview: boolean,
	new_file_name: string,
	-- Feedback
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string, generation: number?): any
	return { to = "provider:moltis", msg = { expected_generation = generation, rpc = method, params = params, id = id } }
end

local function file_request_id(state: State, action: string): string
	return `ag-file-{action}:{state.file_revision}:{state.files_agent}:{state.selected_file or ""}`
end

local function open_file(state: State, path: string, creating: boolean)
	state.file_revision += 1
	state.selected_file = path
	state.file_content = ""
	state.file_ready = false
	state.file_creating = creating
	state.file_saving = false
	state.file_preview = false
	state.error = nil
	return state, { rpc("agents.files.get", { agent_id = state.files_agent, path = path }, file_request_id(state, "get")) }
end

local function load_all(state: State): { any }
	local requests = {
		rpc("agents.list", {}, "ag-list"),
		rpc("agents.presets_list", {}, "ag-presets"),
		rpc("modes.list", {}, "ag-modes"),
		rpc("external_agents.list", {}, "ag-external"),
	}
	if state.tab == "files" then
		table.insert(requests, rpc("agents.files.list", { agent_id = state.files_agent }, `ag-files-list:{state.files_agent}`))
	end
	return requests
end

local function agents_tab(state: State): any
	local cards: { any } = {}
	for _, agent in state.agents do
		local is_default = agent.id == state.default_id or agent.is_default == true
		local badge_text = if agent.emoji and agent.emoji ~= "" then `{agent.emoji} {agent.name or agent.id}` else (agent.name or agent.id)
		table.insert(
			cards,
			ui.row {
				key = agent.id,
				class = "page-card",
				state = if is_default then "active" else nil,
				align = "center",
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { badge_text, weight = "semibold" },
						ui.text { agent.id, size = "small", tone = "muted" },
						is_default and ui.row {
							class = "tag-pill",
							state = "accent",
							ui.text { "Default", size = "small", weight = "medium" },
						},
					},
					agent.theme and agent.theme ~= "" and ui.text { agent.theme, size = "small", tone = "muted" },
				},
				ui.row {
					gap = "small",
					ui.button {
						"Files",
						icon = "file-text",
						small = true,
						variant = "outline",
						msg = { open_files = agent.id },
					},
					ui.button {
						"Edit",
						icon = "pencil",
						small = true,
						variant = "outline",
						msg = { edit_agent = agent },
					},
					not is_default and ui.button {
						"Set Default",
						small = true,
						variant = "ghost",
						msg = { set_default = agent.id },
					},
					agent.id ~= "main" and ui.button {
						icon = "trash-2",
						small = true,
						variant = "ghost",
						tooltip = "Delete agent",
						msg = { delete_agent = agent.id },
					},
				},
			}
		)
	end

	return ui.column {
		gap = "normal",
		state.show_form and ui.column {
			class = "page-form",
			ui.text {
				if state.editing_id then `Edit Agent: {state.editing_id}` else "Create New Agent",
				weight = "semibold",
			},
			not state.editing_id and ui.input {
				id = "ag-id",
				value = state.form_id,
				placeholder = "Agent ID slug (e.g. researcher)",
				change = "form-id",
			},
			ui.row {
				gap = "small",
				ui.input {
					id = "ag-name",
					value = state.form_name,
					placeholder = "Display name",
					change = "form-name",
					grow = true,
				},
				ui.input {
					id = "ag-emoji",
					value = state.form_emoji,
					placeholder = "Emoji",
					change = "form-emoji",
					width = 90,
				},
			},
			ui.input {
				id = "ag-theme",
				value = state.form_theme,
				placeholder = "Theme / short description (optional)",
				change = "form-theme",
			},
			ui.input {
				id = "ag-soul",
				value = state.form_soul,
				placeholder = "SOUL.md personality / instructions (optional)",
				multiline = true,
				rows = 4,
				max_rows = 12,
				change = "form-soul",
			},
			ui.row {
				gap = "small",
				ui.button {
					if state.saving then "Saving…" else "Save Agent",
					icon = "check",
					variant = "primary",
					disabled = state.saving or state.form_name == "",
					msg = "save-agent",
				},
				ui.button { "Cancel", variant = "outline", msg = "cancel-form" },
			},
		},
		#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
			or ui.text {
				if state.loading then "Loading agents…" else "No agents configured yet.",
				size = "small",
				tone = "muted",
			},
	}
end

local function files_tab(state: State): any
	local agent_chips: { any } = {}
	for _, agent in state.agents do
		table.insert(
			agent_chips,
			ui.button {
				agent.name or agent.id,
				small = true,
				variant = if state.files_agent == agent.id then "primary" else "outline",
				msg = { open_files = agent.id },
			}
		)
	end

	local file_rows: { any } = {}
	for _, f in state.files do
		local path = f.path or f.name or ""
		local selected = state.selected_file == path
		table.insert(
			file_rows,
			ui.row {
				key = string.sub(string.gsub("file_" .. tostring(path), "[^%w_%-]", "_"), 1, 64),
				class = "page-card",
				state = if selected then "active" else nil,
				align = "center",
				msg = { open_file = path },
				ui.icon { name = "file-text", size = "small" },
				ui.text { path, size = "small", weight = if selected then "semibold" else "normal", truncate = true },
				ui.spacer(),
				f.source == "root" and ui.text { "root", size = "small", tone = "muted" },
			}
		)
	end

	return ui.column {
		grow = true,
		gap = "normal",
		ui.row {
			gap = "small",
			align = "center",
			wrap = true,
			ui.text { "Agent:", size = "small", tone = "muted" },
			table.unpack(agent_chips),
		},
		ui.row {
			grow = true,
			gap = "normal",
			ui.column {
				width = 240,
				shrink = false,
				gap = "small",
				ui.row {
					gap = "small",
					ui.input {
						id = "ag-new-file",
						value = state.new_file_name,
						placeholder = "SOUL.md, AGENTS.md…",
						change = "new-file-name",
						submit = "create-file",
						grow = true,
					},
					ui.button { icon = "plus", small = true, variant = "outline", msg = "create-file", tooltip = "Open or create file" },
				},
				ui.column {
					grow = true,
					scroll = true,
					gap = "small",
					table.unpack(file_rows),
				},
			},
			ui.column {
				grow = true,
				gap = "small",
				state.selected_file and ui.row {
					align = "center",
					gap = "small",
					ui.text { `{state.files_agent} / {state.selected_file}`, weight = "semibold" },
					ui.spacer(),
					ui.button {
						if state.file_preview then "Edit" else "Preview",
						icon = if state.file_preview then "pencil" else "eye",
						small = true,
						variant = "outline",
						msg = "toggle-preview",
					},
					ui.button {
						if state.file_saving then "Saving…" else "Save File",
						icon = "save",
						small = true,
						variant = "primary",
						disabled = not state.file_ready or state.file_saving,
						msg = "save-file",
					},
				} or ui.text { "Select a workspace file on the left to inspect or edit it.", size = "small", tone = "muted" },
				state.file_ready and not state.file_preview and ui.input {
					id = "ag-file-editor",
					value = state.file_content,
					multiline = true,
					rows = 18,
					max_rows = 30,
					change = "file-content",
					grow = true,
				},
				state.file_ready and state.file_preview and ui.column {
					class = "page-card",
					grow = true,
					scroll = true,
					markdown { text = state.file_content, grow = true },
				},
			},
		},
	}
end

local function presets_tab(state: State): any
	local preset_cards: { any } = {}
	for _, p in state.presets do
		table.insert(
			preset_cards,
			ui.row {
				key = "preset-" .. (p.id or ""),
				class = "page-card",
				align = "center",
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { p.name or p.id, weight = "semibold" },
						p.model and ui.row { class = "tag-pill", ui.text { p.model, size = "small" } },
						p.provenance and ui.row { class = "tag-pill", ui.text { p.provenance, size = "small" } },
					},
					p.theme and ui.text { p.theme, size = "small", tone = "muted", wrap = true },
				},
				ui.button {
					"Create Agent",
					icon = "plus",
					small = true,
					variant = "outline",
					msg = { create_from_preset = p },
				},
			}
		)
	end

	local mode_cards: { any } = {}
	for _, m in state.modes do
		table.insert(
			mode_cards,
			ui.column {
				key = "mode-" .. (m.id or ""),
				class = "page-card",
				gap = "small",
				ui.row {
					align = "center",
					gap = "small",
					ui.text { m.name or m.id, weight = "semibold" },
					ui.text { "/" .. (m.id or ""), size = "small", tone = "muted" },
				},
				m.description and ui.text { m.description, size = "small", tone = "muted", wrap = true },
			}
		)
	end

	return ui.column {
		gap = "large",
		ui.column {
			gap = "small",
			ui.text { `Agent Presets ({#state.presets})`, weight = "semibold" },
			#preset_cards > 0 and ui.column { gap = "small", table.unpack(preset_cards) }
				or ui.text { "No presets available.", size = "small", tone = "muted" },
		},
		ui.column {
			gap = "small",
			ui.text { `Session Modes ({#state.modes})`, weight = "semibold" },
			#mode_cards > 0 and ui.column { gap = "small", table.unpack(mode_cards) }
				or ui.text { "No modes configured.", size = "small", tone = "muted" },
		},
	}
end

local function external_tab(state: State): any
	local cards: { any } = {}
	for _, ext in state.external_agents do
		local available = ext.available == true or ext.installed == true or ext.status == "available"
		table.insert(
			cards,
			ui.row {
				key = ext.id or ext.name or "",
				class = "page-card",
				align = "center",
				ui.icon { name = "terminal", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { ext.name or ext.id, weight = "semibold" },
						ui.row {
							class = "tag-pill",
							state = if available then "success" else "warning",
							ui.text { if available then "Available" else (ext.status or "Unavailable"), size = "small" },
						},
					},
					ext.command and ui.text { ext.command, size = "small", tone = "muted" },
					ext.description and ui.text { ext.description, size = "small", tone = "muted", wrap = true },
				},
			}
		)
	end
	return ui.column {
		gap = "small",
		ui.text { "External ACP Coding Agents", weight = "semibold" },
		ui.text {
			"Coding agents discovered on the Moltis daemon host (Claude Code, Codex, Gemini, OpenCode, etc.) that Moltis can delegate to over ACP.",
			size = "small",
			tone = "muted",
			wrap = true,
		},
		#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
			or ui.text { "No external ACP agents reported by this daemon.", size = "small", tone = "muted" },
	}
end

local function initial_state(): State
	return {
		tab = "agents",
		loading = false,
		agents = {},
		default_id = "main",
		presets = {},
		modes = {},
		external_agents = {},
		show_form = false,
		editing_id = nil,
		form_id = "",
		form_name = "",
		form_emoji = "",
		form_theme = "",
		form_soul = "",
		saving = false,
		files_agent = "main",
		files = {},
		selected_file = nil,
		file_content = "",
		file_revision = 0,
		file_ready = false,
		file_creating = false,
		file_saving = false,
		file_preview = false,
		new_file_name = "",
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Agents",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, load_all(state)
		elseif type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				local tab = state.tab
				local skin_override = state.skin_override
				state = initial_state()
				state.tab = tab
				state.skin_override = skin_override
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and #state.agents == 0 and not state.loading then
				state.loading = true
				return state, load_all(state)
			end
		elseif type(msg) == "table" and msg.tab then
			state.tab = msg.tab
			state.notice = nil
			state.error = nil
			local effects: { any } = {}
			if msg.tab == "files" then
				table.insert(effects, rpc("agents.files.list", { agent_id = state.files_agent }, `ag-files-list:{state.files_agent}`))
			end
			if msg.sync then
				table.insert(effects, { to = "settings-window", msg = { sync_location = { page = "agents", tab = state.tab } } })
			end
			if #effects > 0 then
				return state, effects
			end
		elseif msg == "new-agent" then
			state.tab = "agents"
			state.show_form = true
			state.editing_id = nil
			state.form_id = ""
			state.form_name = ""
			state.form_emoji = ""
			state.form_theme = ""
			state.form_soul = ""
		elseif type(msg) == "table" and msg.edit_agent then
			local a = msg.edit_agent
			state.show_form = true
			state.editing_id = a.id
			state.form_id = a.id
			state.form_name = a.name or a.id
			state.form_emoji = a.emoji or ""
			state.form_theme = a.theme or ""
			state.form_soul = ""
			return state, { rpc("agents.identity.get", { agent_id = a.id }, "ag-identity") }
		elseif msg == "cancel-form" then
			state.show_form = false
			state.editing_id = nil
		elseif type(msg) == "table" and msg.msg == "form-id" then
			state.form_id = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-name" then
			state.form_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-emoji" then
			state.form_emoji = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-theme" then
			state.form_theme = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-soul" then
			state.form_soul = msg.value or ""
		elseif msg == "save-agent" then
			state.saving = true
			state.error = nil
			local id = if state.editing_id then state.editing_id else string.gsub(string.lower(state.form_id ~= "" and state.form_id or state.form_name), "[^a-z0-9_-]", "-")
			state.form_id = id
			local method = if state.editing_id then "agents.update" else "agents.create"
			return state, {
				rpc(method, {
					id = id,
					name = state.form_name,
					emoji = if state.form_emoji ~= "" then state.form_emoji else nil,
					theme = if state.form_theme ~= "" then state.form_theme else nil,
				}, "ag-save"),
			}
		elseif type(msg) == "table" and msg.set_default then
			return state, { rpc("agents.set_default", { id = msg.set_default }, "ag-mutated") }
		elseif type(msg) == "table" and msg.delete_agent then
			return state, { rpc("agents.delete", { id = msg.delete_agent }, "ag-mutated") }
		elseif type(msg) == "table" and msg.create_from_preset then
			local p = msg.create_from_preset
			return state, {
				rpc("agents.create", {
					id = p.id,
					name = p.name or p.id,
					emoji = p.emoji,
					theme = p.theme,
				}, "ag-mutated"),
			}
		elseif type(msg) == "table" and msg.open_files then
			state.tab = "files"
			state.files_agent = msg.open_files
			state.files = {}
			state.file_revision += 1
			state.file_ready = false
			state.selected_file = nil
			state.file_content = ""
			return state, { rpc("agents.files.list", { agent_id = msg.open_files }, `ag-files-list:{state.files_agent}`) }
		elseif type(msg) == "table" and msg.open_file then
			return open_file(state, msg.open_file, false)
		elseif type(msg) == "table" and msg.msg == "new-file-name" then
			state.new_file_name = msg.value or ""
		elseif msg == "create-file" or (type(msg) == "table" and msg.msg == "create-file") then
			local path = string.gsub(state.new_file_name, "^%s*(.-)%s*$", "%1")
			if path ~= "" then
				state.new_file_name = ""
				return open_file(state, path, true)
			end
		elseif type(msg) == "table" and msg.msg == "file-content" and state.file_ready then
			state.file_content = msg.value or ""
		elseif msg == "toggle-preview" then
			state.file_preview = not state.file_preview
		elseif msg == "save-file" and state.selected_file and state.file_ready and not state.file_saving then
			state.file_saving = true
			return state, {
				rpc("agents.files.set", {
					agent_id = state.files_agent,
					path = state.selected_file,
					content = state.file_content,
				}, file_request_id(state, "set"), state.generation),
			}
		elseif type(msg) == "table" and msg.reply == "ag-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.default_id = msg.data.default_id or "main"
				state.agents = if type(msg.data.agents) == "table" then msg.data.agents else msg.data
				local n = #state.agents
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "agents",
								active = n > 0,
								badge = if n > 0 then tostring(n) else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load agents"
			end
		elseif type(msg) == "table" and msg.reply == "ag-presets" then
			if msg.ok and type(msg.data) == "table" then
				state.presets = if type(msg.data.presets) == "table" then msg.data.presets else msg.data
			end
		elseif type(msg) == "table" and msg.reply == "ag-modes" then
			if msg.ok and type(msg.data) == "table" then
				state.modes = if type(msg.data.modes) == "table" then msg.data.modes else msg.data
			end
		elseif type(msg) == "table" and msg.reply == "ag-external" then
			if msg.ok and type(msg.data) == "table" then
				state.external_agents = if type(msg.data.agents) == "table" then msg.data.agents else msg.data
			end
		elseif type(msg) == "table" and msg.reply == "ag-identity" then
			if msg.ok and type(msg.data) == "table" and type(msg.data.soul) == "string" then
				state.form_soul = msg.data.soul
			end
		elseif type(msg) == "table" and msg.reply == "ag-save" then
			state.saving = false
			if msg.ok then
				local saved_id = state.editing_id or state.form_id
				local soul = state.form_soul
				state.show_form = false
				state.editing_id = nil
				state.notice = "Agent saved"
				local sends = load_all(state)
				if soul ~= "" and saved_id ~= "" then
					table.insert(sends, rpc("agents.identity.update_soul", { agent_id = saved_id, soul = soul }, "ag-soul"))
				end
				return state, sends
			else
				state.error = msg.error or "Failed to save agent"
			end
		elseif type(msg) == "table" and msg.reply == "ag-soul" and not msg.ok then
			state.error = msg.error or "Agent saved, but SOUL.md could not be saved"
		elseif type(msg) == "table" and msg.reply == "ag-mutated" then
			if msg.ok then
				state.notice = "Updated agents"
				return state, load_all(state)
			else
				state.error = msg.error or "Action failed"
			end
		elseif type(msg) == "table" and msg.reply == `ag-files-list:{state.files_agent}` then
			if msg.ok and type(msg.data) == "table" then
				state.files = msg.data.files or {}
			end
		elseif type(msg) == "table" and msg.reply == file_request_id(state, "get") and state.selected_file then
			if msg.ok and type(msg.data) == "table" and type(msg.data.content) == "string" then
				state.file_content = msg.data.content
				state.file_ready = true
			elseif state.file_creating and msg.error == "RPC error [INVALID_REQUEST]: file not found" then
				state.file_ready = true
			else
				state.error = msg.error or "Failed to read file"
			end
		elseif type(msg) == "table" and msg.reply == file_request_id(state, "set") then
			state.file_saving = false
			if msg.ok then
				state.notice = `Saved {state.selected_file}`
				return state, { rpc("agents.files.list", { agent_id = state.files_agent }, `ag-files-list:{state.files_agent}`) }
			else
				state.error = msg.error or "Failed to save file"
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
					title = "Agents",
					description = "Manage personas, workspace prompt files, presets, and external ACP coding agents.",
					icon = "bot",
					color = "#6366f1",
					gradient = "180deg, #818cf8, #4f46e5",
					skin = skin,
				},
				settings_empty {
					icon = "bot",
					skin = skin,
					title = "Connect to manage agents",
					description = "Connect to a Moltis daemon to edit personas and workspace prompt files.",
				},
			}
		end

		local body = if state.tab == "files"
			then files_tab(state)
			elseif state.tab == "presets" then presets_tab(state)
			elseif state.tab == "external" then external_tab(state)
			else agents_tab(state)

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = state.tab ~= "files",
			settings_hero {
				title = "Agents",
				description = "Manage personas, workspace prompt files, presets, and external ACP coding agents.",
				icon = "bot",
				color = "#6366f1",
				gradient = "180deg, #818cf8, #4f46e5",
				skin = skin,
				ui.button { "New Agent", icon = "plus", small = true, variant = "primary", msg = "new-agent" },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			ui.row {
				align = "center",
				settings_tabs {
					selected = state.tab,
					skin = skin,
					options = {
						{ id = "agents", label = `Personas ({#state.agents})`, msg = { tab = "agents", sync = true } },
						{ id = "files", label = "Workspace Files", msg = { tab = "files", sync = true } },
						{ id = "presets", label = `Presets & Modes ({#state.presets})`, msg = { tab = "presets", sync = true } },
						{ id = "external", label = `External ACP ({#state.external_agents})`, msg = { tab = "external", sync = true } },
					},
				},
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			body,
		}
	end,
}
