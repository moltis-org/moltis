-- Projects workspace: list, auto-detect, add/edit/delete Moltis projects,
-- configure worktree/sandbox settings, and inspect detected project context.

local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	loading: boolean,
	detecting: boolean,
	projects: { any },
	show_form: boolean,
	editing_id: string?,
	original: any,
	form_id: string,
	form_label: string,
	form_directory: string,
	revision: number?,
	form_branch_prefix: string,
	form_sandbox_image: string,
	form_setup: string,
	form_teardown: string,
	form_prompt: string,
	form_worktree: boolean,
	saving: boolean,
	context_project: string?,
	context_text: string?,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function format_context(data: any): string
	if type(data) == "string" then
		return data
	end
	if type(data) ~= "table" then
		return tostring(data)
	end
	local out: { string } = {}
	for k, v in data do
		if type(v) == "string" then
			table.insert(out, `{k}:\n{v}`)
		elseif type(v) == "table" then
			table.insert(out, `{k}: ({#v} items)`)
		else
			table.insert(out, `{k}: {tostring(v)}`)
		end
	end
	table.sort(out)
	return table.concat(out, "\n\n")
end

local function initial_state(): State
	return {
		loading = false,
		detecting = false,
		projects = {},
		show_form = false,
		editing_id = nil,
		form_id = "",
		form_label = "",
		form_directory = "",
		form_branch_prefix = "",
		form_sandbox_image = "",
		form_setup = "",
		form_teardown = "",
		form_prompt = "",
		form_worktree = false,
		saving = false,
		context_project = nil,
		context_text = nil,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Projects",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, { rpc("projects.list", {}, "proj-list") }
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
			if msg.value and msg.value.connected and (state.revision ~= (msg.value.projects_revision or 0)) and not state.loading then
				state.revision = msg.value.projects_revision or 0
				state.loading = true
				return state, { rpc("projects.list", {}, "proj-list") }
			end
		elseif msg == "detect" then
			state.detecting = true
			state.notice = nil
			state.error = nil
			return state, { rpc("projects.detect", { directories = {} }, "proj-detect") }
		elseif msg == "new-project" then
			state.show_form = true
			state.editing_id = nil
			state.form_id = ""
			state.form_label = ""
			state.form_directory = ""
			state.form_branch_prefix = ""
			state.form_sandbox_image = ""
			state.form_setup = ""
			state.form_teardown = ""
			state.form_prompt = ""
			state.form_worktree = false
		elseif type(msg) == "table" and msg.edit_project then
			local p = msg.edit_project
			state.show_form = true
			state.original = p
			state.editing_id = p.id
			state.form_id = p.id or ""
			state.form_label = p.label or p.id or ""
			state.form_directory = p.directory or ""
			state.form_branch_prefix = p.branch_prefix or ""
			state.form_sandbox_image = p.sandbox_image or ""
			state.form_setup = p.setup_command or ""
			state.form_teardown = p.teardown_command or ""
			state.form_prompt = p.system_prompt or ""
			state.form_worktree = p.auto_worktree == true
		elseif msg == "cancel-form" then
			state.show_form = false
			state.editing_id = nil
		elseif type(msg) == "table" and msg.msg == "form-label" then
			state.form_label = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-dir" then
			state.form_directory = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-branch" then
			state.form_branch_prefix = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-image" then
			state.form_sandbox_image = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-setup" then
			state.form_setup = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-teardown" then
			state.form_teardown = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-prompt" then
			state.form_prompt = msg.value or ""
		elseif msg == "toggle-worktree" then
			state.form_worktree = not state.form_worktree
		elseif msg == "save-project" then
			local dir = string.gsub(state.form_directory, "^%s*(.-)%s*$", "%1")
			if dir == "" and not string.find(state.form_label, "%S") then
				state.error = "Enter a project name"
				return state
			end
			local original = if state.editing_id then state.original else {}
			local base = string.match(dir, "([^/\\]+)/*$") or "project"
			local id = state.editing_id or ""
			local label = if state.form_label ~= "" then state.form_label else base
			state.saving = true
			state.error = nil
			return state, {
				rpc("projects.upsert", {
					id = id,
					created_at = original.created_at,
					detected = original.detected == true,
					code_index_enabled = original.code_index_enabled ~= false,
					label = label,
					directory = if dir ~= "" then dir else nil,
					branch_prefix = if state.form_branch_prefix ~= "" then state.form_branch_prefix else nil,
					sandbox_image = if state.form_sandbox_image ~= "" then state.form_sandbox_image else nil,
					setup_command = if state.form_setup ~= "" then state.form_setup else nil,
					teardown_command = if state.form_teardown ~= "" then state.form_teardown else nil,
					system_prompt = if state.form_prompt ~= "" then state.form_prompt else nil,
					auto_worktree = state.form_worktree,
				}, "proj-save"),
			}
		elseif type(msg) == "table" and msg.delete_project then
			return state, { rpc("projects.delete", { id = msg.delete_project }, "proj-delete") }
		elseif type(msg) == "table" and msg.inspect_context then
			state.context_project = msg.inspect_context
			state.context_text = "Loading project context…"
			return state, { rpc("projects.context", { id = msg.inspect_context }, "proj-context") }
		elseif msg == "close-context" then
			state.context_project = nil
			state.context_text = nil
		elseif type(msg) == "table" and msg.reply == "proj-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.projects = if type(msg.data.projects) == "table" then msg.data.projects else msg.data
				local folders = {}
				for _, project in state.projects do
					if project.id then
						table.insert(folders, { id = project.id, label = project.label or project.id })
					end
				end
				local n = #state.projects
				return state, {
					{ to = "sidebar", msg = { folders = folders, generation = state.generation } },
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "projects",
								active = n > 0,
								badge = if n > 0 then tostring(n) else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load projects"
			end
		elseif type(msg) == "table" and msg.reply == "proj-detect" then
			state.detecting = false
			if msg.ok then
				state.notice = "Project auto-detection completed"
				return state, { rpc("projects.list", {}, "proj-list") }
			else
				state.error = msg.error or "Auto-detect failed"
			end
		elseif type(msg) == "table" and msg.reply == "proj-save" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.editing_id = nil
				state.notice = "Project saved"
				return state, { rpc("projects.list", {}, "proj-list") }
			else
				state.error = msg.error or "Failed to save project"
			end
		elseif type(msg) == "table" and msg.reply == "proj-delete" then
			if msg.ok then
				state.notice = "Project removed"
				return state, { rpc("projects.list", {}, "proj-list") }
			else
				state.error = msg.error or "Failed to remove project"
			end
		elseif type(msg) == "table" and msg.reply == "proj-context" then
			if msg.ok then
				state.context_text = format_context(msg.data)
			else
				state.context_text = "Error: " .. (msg.error or "unavailable")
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
				ui.text { "Connect to a Moltis daemon to manage projects.", tone = "muted" },
			}
		end

		local cards: { any } = {}
		for _, p in state.projects do
			table.insert(
				cards,
				ui.column {
					key = string.sub(string.gsub("proj_" .. tostring(p.id or p.directory or ""), "[^%w_%-]", "_"), 1, 64),
					class = "page-card",
					gap = "small",
					ui.row {
						align = "center",
						gap = "small",
						ui.icon { name = "folder-git-2", size = "normal" },
						ui.column {
							grow = true,
							gap = "none",
							ui.row {
								align = "center",
								gap = "small",
								ui.text { p.label or p.id, weight = "semibold" },
								p.auto_worktree and ui.row { class = "tag-pill", state = "accent", ui.text { "Auto-Worktree", size = "small" } },
								p.code_index_enabled and ui.row { class = "tag-pill", state = "success", ui.text { "Indexed", size = "small" } },
								p.detected and ui.row { class = "tag-pill", ui.text { "Detected", size = "small" } },
							},
							ui.text { p.directory or "Chats only", size = "small", tone = "muted" },
						},
						ui.button { "Context", icon = "eye", small = true, variant = "outline", msg = { inspect_context = p.id } },
						ui.button { "Edit", icon = "pencil", small = true, variant = "outline", msg = { edit_project = p } },
						ui.button { icon = "trash-2", small = true, variant = "ghost", tooltip = "Delete project", msg = { delete_project = p.id } },
					},
					p.system_prompt and p.system_prompt ~= "" and ui.text { p.system_prompt, size = "small", tone = "muted", wrap = true },
				}
			)
		end

		local skin = if state.skin_override == "macos" or state.skin_override == "windows" or state.skin_override == "linux"
			then state.skin_override
			elseif app.window and app.window.platform == "windows" then "windows"
			elseif app.window and app.window.platform == "linux" then "linux"
			else "macos"
		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Projects",
				description = "Group chats by name. Link a directory for code context and worktrees.",
				icon = "folder-git-2",
				color = "#2563eb",
				gradient = "180deg, #3b82f6, #1d4ed8",
				skin = skin,
				ui.button {
					if state.detecting then "Detecting…" else "Auto-Detect",
					icon = if state.detecting then "loader-circle" else "radar",
					small = true,
					variant = "outline",
					disabled = state.detecting,
					msg = "detect",
				},
				ui.button { "Add Project", icon = "plus", small = true, variant = "primary", msg = "new-project" },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				class = "page-form",
				ui.text { if state.editing_id then `Edit Project: {state.editing_id}` else "Add Project", weight = "semibold" },
				ui.row {
					gap = "small",
					ui.input { id = "proj-label", value = state.form_label, placeholder = "Project name", change = "form-label", width = 220 },
					ui.input { id = "proj-dir", value = state.form_directory, placeholder = "Directory (optional)", change = "form-dir", grow = true },
				},
				state.form_directory ~= "" and ui.row {
					gap = "small",
					align = "center",
					ui.input { id = "proj-branch", value = state.form_branch_prefix, placeholder = "Branch prefix (optional)", change = "form-branch", width = 220 },
					ui.input { id = "proj-image", value = state.form_sandbox_image, placeholder = "Sandbox image (optional)", change = "form-image", grow = true },
					ui.button {
						if state.form_worktree then "Auto-Worktree: On" else "Auto-Worktree: Off",
						small = true,
						variant = if state.form_worktree then "primary" else "outline",
						msg = "toggle-worktree",
					},
				},
				state.form_directory ~= "" and ui.row {
					gap = "small",
					ui.input { id = "proj-setup", value = state.form_setup, placeholder = "Setup command (optional)", change = "form-setup", grow = true },
					ui.input { id = "proj-teardown", value = state.form_teardown, placeholder = "Teardown command (optional)", change = "form-teardown", grow = true },
				},
				ui.input {
					id = "proj-prompt",
					value = state.form_prompt,
					placeholder = "Project system prompt instructions (optional)",
					multiline = true,
					rows = 3,
					change = "form-prompt",
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Project", icon = "check", variant = "primary", disabled = state.saving, msg = "save-project" },
					ui.button { "Cancel", variant = "outline", msg = "cancel-form" },
				},
			},
			state.context_project and ui.column {
				class = "page-form",
				ui.row {
					align = "center",
					ui.text { `Project Context: {state.context_project}`, weight = "semibold" },
					ui.spacer(),
					ui.button { icon = "x", small = true, variant = "ghost", msg = "close-context" },
				},
				ui.column {
					class = "code-box",
					ui.text { state.context_text or "", size = "small", wrap = true },
				},
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or settings_empty {
					icon = "folder-git-2",
					skin = skin,
					title = if state.loading then "Loading projects…" else "No projects configured yet",
					description = "Click Auto-Detect to discover git repositories or Add Project to create one manually.",
				},
		}
	end,
}
