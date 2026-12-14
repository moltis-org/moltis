-- AI Providers & Models workspace: configure provider API keys / OAuth /
-- custom OpenAI-compatible endpoints, enable/disable & test models in the
-- catalog, auto-detect supported models, and browse local llama.cpp models.

local settings_tabs = use "settings-tabs"
local settings_switch = use "settings-switch"
local status_pill = use "status-pill"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_empty = use "settings-empty"

local function resolve_skin(override: string?, window: any): string
	if override == "macos" or override == "windows" or override == "linux" then
		return override
	end
	local platform = window and window.platform
	if platform == "windows" then
		return "windows"
	elseif platform == "linux" then
		return "linux"
	end
	return "macos"
end

type State = {
	skin_override: string,
	generation: number?,
	epoch: number?,
	server_id: string?,
	editor: number,
	sequence: number,
	pending: { [string]: number },
	saves: { [number]: number },
	tab: string,
	loading: boolean,
	providers: { any },
	models: { any },
	local_status: any,
	local_models: { any },
	model_filter: string,
	-- Configure provider form
	config_provider: string?,
	form_api_key: string,
	form_base_url: string,
	form_model: string,
	-- Add custom provider form
	show_custom: boolean,
	custom_name: string,
	custom_url: string,
	custom_key: string,
	custom_model: string,
	-- Local HF search
	hf_query: string,
	hf_results: { any },
	hf_searching: boolean,
	detecting: boolean,
	saving: boolean,
	notice: string?,
	error: string?,
}

local function rpc(state: State, method: string, params: any, name: string): any
	state.sequence += 1
	if name == "pr-saved" then
		-- A save can finish after this editor closes or another save starts.
		state.saves[state.sequence] = state.editor
	else
		state.pending[name] = state.sequence
	end
	return { to = "provider:moltis", msg = {
		rpc = method, params = params, server_id = state.server_id, expected_generation = state.generation, expected_epoch = state.epoch,
		id = { name = name, sequence = state.sequence, generation = state.generation, epoch = state.epoch, server_id = state.server_id },
	} }
end

local function load_all(state: State): { any }
	state.loading = true
	return {
		rpc(state, "providers.available", {}, "pr-avail"),
		rpc(state, "models.list_all", {}, "pr-models"),
		rpc(state, "providers.local.status", {}, "pr-local-status"),
		rpc(state, "providers.local.models", {}, "pr-local-models"),
	}
end

local function clear_form(state: State)
	state.editor += 1
	state.saving = false
	state.config_provider = nil
	state.show_custom = false
	state.form_api_key = ""
	state.form_base_url = ""
	state.form_model = ""
	state.custom_key = ""
	state.custom_name = ""
	state.custom_url = ""
	state.custom_model = ""
end

-- Settings loads the full catalog. Chat needs the enabled models from
-- models.list as well, even when the gateway emits no models.updated event.
local function reload_catalog(state: State): { any }
	local requests = load_all(state)
	if state.generation ~= nil then
		table.insert(requests, {
			to = "provider:moltis",
			msg = { refresh_models = true, server_id = state.server_id, expected_generation = state.generation, expected_epoch = state.epoch },
		})
	end
	return requests
end

local function initial_state(): State
	return {
		skin_override = "auto",
		tab = "providers",
		editor = 0,
		sequence = 0,
		pending = {},
		saves = {},
		loading = false,
		providers = {},
		models = {},
		local_status = nil,
		local_models = {},
		model_filter = "",
		config_provider = nil,
		form_api_key = "",
		form_base_url = "",
		form_model = "",
		show_custom = false,
		custom_name = "",
		custom_url = "",
		custom_key = "",
		custom_model = "",
		hf_query = "",
		hf_results = {},
		hf_searching = false,
		detecting = false,
		saving = false,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "AI Providers",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.topic == "provider/moltis" then
			local m = msg.value
			local server = m and m.connected and m.active_server and m.active_server.id or nil
			local generation = m and m.generation
			local epoch = m and m.data_epoch
			if server ~= state.server_id or generation ~= state.generation or epoch ~= state.epoch then
				local previous = state
				state = initial_state()
				state.skin_override = previous.skin_override
				state.editor = previous.editor + 1
				state.sequence = previous.sequence
				state.server_id = server
				state.generation = generation
				state.epoch = epoch
				if server and generation ~= nil and epoch ~= nil then return state, load_all(state) end
			end
			return state
		end
		if type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		end
		if type(msg) == "table" and (msg.navigate_tab == "providers" or msg.navigate_tab == "models" or msg.navigate_tab == "local") then
			clear_form(state)
			state.tab = msg.navigate_tab
			state.notice = nil
			state.error = nil
			return state
		end
		if not state.server_id or state.generation == nil or state.epoch == nil then return state end
		if type(msg) == "table" and msg.setup_provider then
			if msg.generation ~= state.generation or msg.epoch ~= state.epoch or msg.server_id ~= state.server_id then return state end
			clear_form(state)
			state.tab = "providers"
			state.error, state.notice = nil, nil
			if msg.oauth then
				return state, { rpc(state, "providers.oauth.start", { provider = msg.setup_provider }, "pr-oauth") }
			end
			if msg.setup_provider ~= "" then state.config_provider = msg.setup_provider end
			return state, load_all(state)
		end
		if msg == "leave-setup" then
			clear_form(state)
			return state
		end
		if msg == "load" then
			state.error = nil
			return state, load_all(state)
		end
		if type(msg) ~= "table" then return state end
		local target = msg.reply or msg
		if type(target) ~= "table" or target.generation ~= state.generation
			or target.epoch ~= state.epoch or target.server_id ~= state.server_id then return state end
		if msg.reply then
			if not target.name or type(target.sequence) ~= "number" then return state end
			if target.name == "pr-saved" then
				local editor = state.saves[target.sequence]
				if not editor then return state end
				state.saves[target.sequence] = nil
				if editor ~= state.editor then
					if msg.ok then return state, reload_catalog(state) end
					return state
				end
			else
				if state.pending[target.name] ~= target.sequence then return state end
				state.pending[target.name] = nil
			end
			msg = { reply = target.name, data = msg.data, ok = msg.ok, error = msg.error }
		elseif msg.editor ~= state.editor then
			return state
		end

		if msg.tab then
			clear_form(state)
			state.tab = msg.tab
			state.notice = nil
			state.error = nil
			return state, { { to = "settings-window", msg = { sync_location = { page = "providers", tab = state.tab } } } }
		elseif msg.open_config then
			clear_form(state)
			state.config_provider = msg.open_config
		elseif msg.msg == "close-config" then
			clear_form(state)
		elseif msg.msg == "toggle-custom" then
			local show = not state.show_custom
			clear_form(state)
			state.show_custom = show
		elseif msg.msg == "load" then
			return state, load_all(state)
		elseif msg.msg == "form-key" then
			state.form_api_key = msg.value or ""
		elseif msg.msg == "form-url" then
			state.form_base_url = msg.value or ""
		elseif msg.msg == "form-model" then
			state.form_model = msg.value or ""
		elseif msg.msg == "custom-name" then
			state.custom_name = msg.value or ""
		elseif msg.msg == "custom-url" then
			state.custom_url = msg.value or ""
		elseif msg.msg == "custom-key" then
			state.custom_key = msg.value or ""
		elseif msg.msg == "custom-model" then
			state.custom_model = msg.value or ""
		elseif msg.msg == "model-filter" then
			state.model_filter = msg.value or ""
		elseif msg.msg == "hf-query" then
			state.hf_query = msg.value or ""
		elseif msg.msg == "save-key" and state.config_provider and not state.saving then
			state.saving = true
			state.editor += 1
			state.error = nil
			local payload: { [string]: any } = {
				provider = state.config_provider,
				apiKey = state.form_api_key,
			}
			if state.form_base_url ~= "" then
				payload.baseUrl = state.form_base_url
			end
			if state.form_model ~= "" then
				payload.model = state.form_model
			end
			state.form_api_key = ""
			return state, { rpc(state, "providers.save_key", payload, "pr-saved") }
		elseif msg.msg == "save-custom" and state.show_custom and not state.saving then
			if state.custom_name == "" or state.custom_url == "" then
				state.error = "Provider name and base URL are required"
				return state
			end
			state.saving = true
			state.editor += 1
			state.error = nil
			local key = state.custom_key
			state.custom_key = ""
			return state, {
				rpc(state, "providers.add_custom", {
					name = state.custom_name,
					baseUrl = state.custom_url,
					apiKey = if key ~= "" then key else nil,
					model = if state.custom_model ~= "" then state.custom_model else nil,
				}, "pr-saved"),
			}
		elseif msg.remove_key then
			return state, { rpc(state, "providers.remove_key", { provider = msg.remove_key }, "pr-mutated") }
		elseif msg.start_oauth then
			return state, { rpc(state, "providers.oauth.start", { provider = msg.start_oauth }, "pr-oauth") }
		elseif msg.toggle_model then
			local method = if msg.disabled then "models.enable" else "models.disable"
			return state, { rpc(state, method, { modelId = msg.toggle_model }, "pr-mutated") }
		elseif msg.test_model then
			state.notice = `Testing {msg.test_model}…`
			return state, { rpc(state, "models.test", { modelId = msg.test_model }, "pr-test") }
		elseif msg.msg == "detect-models" then
			state.detecting = true
			return state, { rpc(state, "models.detect_supported", {}, "pr-detected") }
		elseif msg.msg == "hf-search" then
			if state.hf_query ~= "" then
				state.hf_searching = true
				return state, { rpc(state, "providers.local.search_hf", { query = state.hf_query }, "pr-hf") }
			end
		elseif msg.reply == "pr-avail" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.providers = msg.data.providers or msg.data
			elseif not msg.ok then
				state.error = msg.error or "Failed to load providers"
			end
		elseif msg.reply == "pr-models" then
			if msg.ok and type(msg.data) == "table" then
				state.models = msg.data.models or msg.data
			end
		elseif msg.reply == "pr-local-status" then
			if msg.ok then
				state.local_status = msg.data
			end
		elseif msg.reply == "pr-local-models" then
			if msg.ok and type(msg.data) == "table" then
				state.local_models = msg.data.models or msg.data
			end
		elseif msg.reply == "pr-saved" then
			state.saving = false
			if msg.ok then
				clear_form(state)
				state.notice = "Provider configuration saved"
				return state, reload_catalog(state)
			else
				state.error = msg.error or "Failed to save provider"
			end
		elseif msg.reply == "pr-oauth" then
			if msg.ok and type(msg.data) == "table" then
				if msg.data.alreadyAuthenticated then
					state.notice = "Already signed in"
					return state, reload_catalog(state)
				end
				local url = msg.data.authUrl or msg.data.verificationUriComplete or msg.data.verificationUri
				if type(url) == "string" and string.match(url, "^https?://") then
					state.notice = if msg.data.userCode then "Enter code " .. msg.data.userCode .. " in your browser." else "Complete sign-in in your browser."
					return state, { { to = "app:open", msg = url } }
				end
				state.error = "Provider returned no verification URL"
			else
				state.error = msg.error or "Could not start OAuth"
			end
		elseif msg.reply == "pr-test" then
			if msg.ok then
				state.notice = "Model test succeeded"
			else
				state.error = msg.error or "Model test failed"
			end
		elseif msg.reply == "pr-detected" then
			state.detecting = false
			if msg.ok then
				state.notice = "Model detection completed"
				return state, reload_catalog(state)
			else
				state.error = msg.error or "Detection failed"
			end
		elseif msg.reply == "pr-hf" then
			state.hf_searching = false
			if msg.ok and type(msg.data) == "table" then
				state.hf_results = msg.data.models or msg.data.results or msg.data
			else
				state.error = msg.error or "HuggingFace search failed"
			end
		elseif msg.reply == "pr-mutated" then
			if msg.ok then
				state.notice = "Updated providers & models"
				return state, reload_catalog(state)
			else
				state.error = msg.error or "Action failed"
			end
		end
	end,

	view = function(state: State, app: any)
		local skin = resolve_skin(state.skin_override, app.window)
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				scroll = true,
				settings_hero {
					title = "AI Providers",
					description = "Manage API keys, OAuth providers, custom endpoints, model catalog, and local models.",
					icon = "layers",
					color = "#16a34a",
					gradient = "180deg, #22c55e, #15803d",
					skin = skin,
				},
				settings_empty {
					icon = "layers",
					title = "Connect to manage AI providers",
					description = "Connect to a Moltis daemon to configure LLM providers and models.",
					skin = skin,
				},
			}
		end

		local function action(value: any): any
			local message = if type(value) == "string" then { msg = value } else value
			message.server_id = state.server_id
			message.generation = state.generation
			message.epoch = state.epoch
			message.editor = state.editor
			return message
		end
		local provider_rows: { any } = {}
		for _, p in state.providers do
			local name = p.name or p.id or ""
			local configured = p.configured == true
			local auth_type = p.authType or p.auth_type or "api-key"
			local desc = if p.defaultBaseUrl then `{auth_type} · {p.defaultBaseUrl}` else auth_type
			table.insert(provider_rows, settings_item {
				title = p.displayName or p.display_name or name,
				description = desc,
				icon = "layers",
				badge = status_pill {
					label = if configured then "Configured" else "Not configured",
					tone = if configured then "success" else "neutral",
					dot = configured,
				},
				auth_type == "oauth" and ui.button { "Sign in (OAuth)", icon = "external-link", small = true, variant = "outline", msg = action({ start_oauth = name }) },
				ui.button { if configured then "Update Key" else "Configure", small = true, variant = if configured then "outline" else "primary", msg = action({ open_config = name }) },
				configured and ui.button { icon = "trash-2", small = true, variant = "ghost", tooltip = "Remove credentials", msg = action({ remove_key = name }) },
			})
		end

		local model_rows: { any } = {}
		local q = string.lower(state.model_filter)
		for _, m in state.models do
			local id = m.id or ""
			local label = m.displayName or m.display_name or id
			local prov = m.provider or ""
			if q == "" or string.find(string.lower(label .. " " .. id .. " " .. prov), q, 1, true) ~= nil then
				local disabled = m.disabled == true
				local caps: { string } = { prov }
				if m.supportsTools then table.insert(caps, "tools") end
				if m.supportsReasoning then table.insert(caps, "reasoning") end
				if m.supportsVision then table.insert(caps, "vision") end
				table.insert(model_rows, settings_item {
					title = label,
					description = `{id} · {table.concat(caps, " · ")}`,
					ui.button { "Test", small = true, variant = "ghost", msg = action({ test_model = id }) },
					settings_switch { on = not disabled, skin = skin, msg = action({ toggle_model = id, disabled = disabled }) },
				})
			end
		end

		local local_rows: { any } = {}
		for _, lm in state.local_models do
			table.insert(local_rows, settings_item {
				title = lm.displayName or lm.name or lm.id,
				description = lm.description,
				icon = "cpu",
				lm.downloaded and status_pill { label = "Downloaded", tone = "success", dot = true },
			})
		end

		local hf_rows: { any } = {}
		for _, hit in state.hf_results do
			table.insert(hf_rows, settings_item {
				title = hit.id or hit.repo or hit.name,
				description = if hit.downloads then `{hit.downloads} downloads` else nil,
				icon = "download",
			})
		end

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "AI Providers",
				description = "Manage API keys, OAuth providers, custom endpoints, model catalog, and local models.",
				icon = "layers",
				color = "#16a34a",
				gradient = "180deg, #22c55e, #15803d",
				skin = skin,
				ui.button { "Custom Provider", icon = "plus", small = true, variant = "outline", msg = action("toggle-custom") },
				ui.button {
					if state.detecting then "Detecting…" else "Detect Models",
					icon = "sparkles",
					small = true,
					variant = "outline",
					disabled = state.detecting,
					msg = action("detect-models"),
				},
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = action("load") },
			},
			ui.row {
				align = "center",
				settings_tabs {
					selected = state.tab,
					skin = skin,
					options = {
						{ id = "providers", label = `Providers ({#state.providers})`, msg = action({ tab = "providers" }) },
						{ id = "models", label = `Models ({#state.models})`, msg = action({ tab = "models" }) },
						{ id = "local", label = `Local Models ({#state.local_models})`, msg = action({ tab = "local" }) },
					},
				},
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.config_provider and settings_group {
				title = `Configure Provider: {state.config_provider}`,
				padded = true,
				skin = skin,
				ui.input { secret = true, disabled = state.saving, value = if state.form_api_key == "" then "" else nil, placeholder = "API key (stored securely in provider_keys.json)", change = action("form-key") },
				ui.row {
					gap = "small",
					ui.input { id = "pr-url", value = state.form_base_url, placeholder = "Base URL override (optional)", change = action("form-url"), grow = true },
					ui.input { id = "pr-model", value = state.form_model, placeholder = "Default model (optional)", change = action("form-model"), width = 220 },
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Key", icon = "check", small = true, variant = "primary", disabled = state.saving, msg = action("save-key") },
					ui.button { "Cancel", small = true, variant = "outline", msg = action("close-config") },
				},
			},
			state.show_custom and settings_group {
				title = "Add Custom OpenAI-Compatible Provider",
				padded = true,
				skin = skin,
				ui.row {
					gap = "small",
					ui.input { id = "pr-cname", value = state.custom_name, placeholder = "Provider name (e.g. my-vllm)", change = action("custom-name"), width = 200 },
					ui.input { id = "pr-curl", value = state.custom_url, placeholder = "https://api.example.com/v1", change = action("custom-url"), grow = true },
				},
				ui.row {
					gap = "small",
					ui.input { secret = true, disabled = state.saving, value = if state.custom_key == "" then "" else nil, placeholder = "API key (optional)", change = action("custom-key") },
					ui.input { id = "pr-cmodel", value = state.custom_model, placeholder = "Default model ID", change = action("custom-model"), width = 220 },
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Adding…" else "Add Provider", icon = "plus", small = true, variant = "primary", disabled = state.saving, msg = action("save-custom") },
					ui.button { "Cancel", small = true, variant = "outline", msg = action("toggle-custom") },
				},
			},
			state.tab == "providers" and (#provider_rows > 0 and settings_group { title = "Configured & Available Providers", skin = skin, table.unpack(provider_rows) }
				or settings_empty { icon = "layers", skin = skin, title = if state.loading then "Loading providers…" else "No providers available" }),
			state.tab == "models" and ui.column {
				gap = "normal",
				settings_group {
					title = "Filter Catalog",
					padded = true,
					skin = skin,
					ui.input { id = "pr-mfilter", value = state.model_filter, placeholder = "Filter models by name or provider…", change = action("model-filter") },
				},
				#model_rows > 0 and settings_group { title = `Models ({#model_rows})`, skin = skin, table.unpack(model_rows) }
					or settings_empty { icon = "layers", skin = skin, title = "No matching models", description = "Try a different filter or run Detect Models above." },
			},
			state.tab == "local" and ui.column {
				gap = "normal",
				settings_group {
					title = "Search HuggingFace GGUF Models",
					padded = true,
					skin = skin,
					ui.row {
						gap = "small",
						ui.input { id = "pr-hf-q", value = state.hf_query, placeholder = "Search HuggingFace GGUF models…", change = action("hf-query"), submit = action("hf-search"), grow = true },
						ui.button { if state.hf_searching then "Searching…" else "Search HF", icon = "search", small = true, variant = "primary", disabled = state.hf_searching, msg = action("hf-search") },
					},
				},
				#hf_rows > 0 and settings_group { title = "HuggingFace Results", skin = skin, table.unpack(hf_rows) },
				#local_rows > 0 and settings_group { title = "Installed Local Models", skin = skin, table.unpack(local_rows) }
					or settings_empty { icon = "cpu", skin = skin, title = "No local llama.cpp models installed", description = "Search HuggingFace GGUF models above to browse offline models." },
			},
		}
	end,
}
