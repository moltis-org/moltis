-- LLM Providers & Models workspace: configure provider API keys / OAuth /
-- custom OpenAI-compatible endpoints, enable/disable & test models in the
-- catalog, auto-detect supported models, and browse local llama.cpp models.

local secret_field = use "secret-field"

type State = {
	generation: number?,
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

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		rpc("providers.available", {}, "pr-avail"),
		rpc("models.list_all", {}, "pr-models"),
		rpc("providers.local.status", {}, "pr-local-status"),
		rpc("providers.local.models", {}, "pr-local-models"),
	}
end

-- Settings loads the full catalog. Chat needs the enabled models from
-- models.list as well, even when the gateway emits no models.updated event.
local function reload_catalog(state: State): { any }
	local requests = load_all()
	if state.generation ~= nil then
		table.insert(requests, {
			to = "provider:moltis",
			msg = { refresh_models = true, expected_generation = state.generation },
		})
	end
	return requests
end

local function initial_state(): State
	return {
		tab = "providers",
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
	title = "LLMs & Models",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, load_all()
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				state = initial_state()
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and #state.providers == 0 and not state.loading then
				state.loading = true
				return state, load_all()
			end
		elseif type(msg) == "table" and msg.tab then
			state.tab = msg.tab
			state.notice = nil
			state.error = nil
		elseif type(msg) == "table" and msg.open_config then
			state.config_provider = msg.open_config
			state.form_api_key = ""
			state.form_base_url = ""
			state.form_model = ""
			state.show_custom = false
		elseif msg == "close-config" then
			state.config_provider = nil
		elseif msg == "toggle-custom" then
			state.show_custom = not state.show_custom
			state.config_provider = nil
		elseif type(msg) == "table" and msg.msg == "form-key" then
			state.form_api_key = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-url" then
			state.form_base_url = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-model" then
			state.form_model = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "custom-name" then
			state.custom_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "custom-url" then
			state.custom_url = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "custom-key" then
			state.custom_key = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "custom-model" then
			state.custom_model = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "model-filter" then
			state.model_filter = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "hf-query" then
			state.hf_query = msg.value or ""
		elseif msg == "save-key" and state.config_provider then
			state.saving = true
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
			return state, { rpc("providers.save_key", payload, "pr-saved") }
		elseif msg == "save-custom" then
			if state.custom_name == "" or state.custom_url == "" then
				state.error = "Provider name and base URL are required"
				return state
			end
			state.saving = true
			state.error = nil
			return state, {
				rpc("providers.add_custom", {
					name = state.custom_name,
					baseUrl = state.custom_url,
					apiKey = if state.custom_key ~= "" then state.custom_key else nil,
					model = if state.custom_model ~= "" then state.custom_model else nil,
				}, "pr-saved"),
			}
		elseif type(msg) == "table" and msg.remove_key then
			return state, { rpc("providers.remove_key", { provider = msg.remove_key }, "pr-mutated") }
		elseif type(msg) == "table" and msg.start_oauth then
			return state, { rpc("providers.oauth.start", { provider = msg.start_oauth }, "pr-oauth") }
		elseif type(msg) == "table" and msg.toggle_model then
			local method = if msg.disabled then "models.enable" else "models.disable"
			return state, { rpc(method, { modelId = msg.toggle_model }, "pr-mutated") }
		elseif type(msg) == "table" and msg.test_model then
			state.notice = `Testing {msg.test_model}…`
			return state, { rpc("models.test", { modelId = msg.test_model }, "pr-test") }
		elseif msg == "detect-models" then
			state.detecting = true
			return state, { rpc("models.detect_supported", {}, "pr-detected") }
		elseif msg == "hf-search" or (type(msg) == "table" and msg.msg == "hf-search") then
			if state.hf_query ~= "" then
				state.hf_searching = true
				return state, { rpc("providers.local.search_hf", { query = state.hf_query }, "pr-hf") }
			end
		elseif type(msg) == "table" and msg.reply == "pr-avail" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.providers = msg.data.providers or msg.data
			elseif not msg.ok then
				state.error = msg.error or "Failed to load providers"
			end
		elseif type(msg) == "table" and msg.reply == "pr-models" then
			if msg.ok and type(msg.data) == "table" then
				state.models = msg.data.models or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "pr-local-status" then
			if msg.ok then
				state.local_status = msg.data
			end
		elseif type(msg) == "table" and msg.reply == "pr-local-models" then
			if msg.ok and type(msg.data) == "table" then
				state.local_models = msg.data.models or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "pr-saved" then
			state.saving = false
			if msg.ok then
				state.config_provider = nil
				state.show_custom = false
				state.form_api_key = ""
				state.notice = "Provider configuration saved"
				return state, reload_catalog(state)
			else
				state.error = msg.error or "Failed to save provider"
			end
		elseif type(msg) == "table" and msg.reply == "pr-oauth" then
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
		elseif type(msg) == "table" and msg.reply == "pr-test" then
			if msg.ok then
				state.notice = "Model test succeeded"
			else
				state.error = msg.error or "Model test failed"
			end
		elseif type(msg) == "table" and msg.reply == "pr-detected" then
			state.detecting = false
			if msg.ok then
				state.notice = "Model detection completed"
				return state, reload_catalog(state)
			else
				state.error = msg.error or "Detection failed"
			end
		elseif type(msg) == "table" and msg.reply == "pr-hf" then
			state.hf_searching = false
			if msg.ok and type(msg.data) == "table" then
				state.hf_results = msg.data.models or msg.data.results or msg.data
			else
				state.error = msg.error or "HuggingFace search failed"
			end
		elseif type(msg) == "table" and msg.reply == "pr-mutated" then
			if msg.ok then
				state.notice = "Updated providers & models"
				return state, reload_catalog(state)
			else
				state.error = msg.error or "Action failed"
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
				ui.text { "Connect to a Moltis daemon to manage LLM providers.", tone = "muted" },
			}
		end

		local provider_cards: { any } = {}
		for _, p in state.providers do
			local name = p.name or p.id or ""
			local configured = p.configured == true
			local auth_type = p.authType or p.auth_type or "api-key"
			table.insert(provider_cards, ui.row {
				key = name,
				class = "page-card",
				state = if configured then "active" else nil,
				align = "center",
				gap = "small",
				ui.icon { name = "layers", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { p.displayName or p.display_name or name, weight = "semibold" },
						ui.row {
							class = "tag-pill",
							state = if configured then "success" else nil,
							ui.text { if configured then "Configured" else "Not configured", size = "small" },
						},
						ui.row { class = "tag-pill", ui.text { auth_type, size = "small" } },
					},
					p.defaultBaseUrl and ui.text { p.defaultBaseUrl, size = "small", tone = "muted", truncate = true },
				},
				auth_type == "oauth" and ui.button { "Sign in (OAuth)", icon = "external-link", small = true, variant = "outline", msg = { start_oauth = name } },
				ui.button { if configured then "Update Key" else "Configure", small = true, variant = if configured then "outline" else "primary", msg = { open_config = name } },
				configured and ui.button { icon = "trash-2", small = true, variant = "ghost", tooltip = "Remove credentials", msg = { remove_key = name } },
			})
		end

		local model_cards: { any } = {}
		local q = string.lower(state.model_filter)
		for _, m in state.models do
			local id = m.id or ""
			local label = m.displayName or m.display_name or id
			local prov = m.provider or ""
			if q == "" or string.find(string.lower(label .. " " .. id .. " " .. prov), q, 1, true) ~= nil then
				local disabled = m.disabled == true
				table.insert(model_cards, ui.row {
					key = string.sub(string.gsub("mdl_" .. tostring(id), "[^%w_%-]", "_"), 1, 64),
					class = "page-card",
					align = "center",
					gap = "small",
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { label, weight = "semibold" },
							ui.row { class = "tag-pill", ui.text { prov, size = "small" } },
							m.supportsTools and ui.row { class = "tag-pill", state = "accent", ui.text { "tools", size = "small" } },
							m.supportsReasoning and ui.row { class = "tag-pill", state = "accent", ui.text { "reasoning", size = "small" } },
							m.supportsVision and ui.row { class = "tag-pill", ui.text { "vision", size = "small" } },
						},
						ui.text { id, size = "small", tone = "muted" },
					},
					ui.button { "Test", small = true, variant = "ghost", msg = { test_model = id } },
					ui.button { if disabled then "Enable" else "Disable", small = true, variant = if disabled then "primary" else "outline", msg = { toggle_model = id, disabled = disabled } },
				})
			end
		end

		local local_cards: { any } = {}
		for _, lm in state.local_models do
			table.insert(local_cards, ui.row {
				key = lm.id or lm.name or "",
				class = "page-card",
				align = "center",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { lm.displayName or lm.name or lm.id, weight = "semibold" },
					lm.description and ui.text { lm.description, size = "small", tone = "muted", wrap = true },
				},
				lm.downloaded and ui.row { class = "tag-pill", state = "success", ui.text { "Downloaded", size = "small" } },
			})
		end

		local hf_cards: { any } = {}
		for _, hit in state.hf_results do
			table.insert(hf_cards, ui.row {
				key = hit.id or hit.repo or "",
				class = "page-card",
				align = "center",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { hit.id or hit.repo or hit.name, weight = "semibold" },
					hit.downloads and ui.text { `{hit.downloads} downloads`, size = "small", tone = "muted" },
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
					ui.text { "LLMs & Models", size = "title", weight = "semibold" },
					ui.text { "Manage API keys, OAuth providers, custom endpoints, model catalog, and local models.", size = "small", tone = "muted" },
				},
				ui.button { "Custom Provider", icon = "plus", variant = "outline", msg = "toggle-custom" },
				ui.button {
					if state.detecting then "Detecting…" else "Detect Models",
					icon = "sparkles",
					variant = "outline",
					disabled = state.detecting,
					msg = "detect-models",
				},
				ui.button { icon = "rotate-cw", variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			ui.row {
				gap = "small",
				ui.button { `Providers ({#state.providers})`, small = true, variant = if state.tab == "providers" then "primary" else "outline", msg = { tab = "providers" } },
				ui.button { `Models ({#state.models})`, small = true, variant = if state.tab == "models" then "primary" else "outline", msg = { tab = "models" } },
				ui.button { `Local Models ({#state.local_models})`, small = true, variant = if state.tab == "local" then "primary" else "outline", msg = { tab = "local" } },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.config_provider and ui.column {
				class = "page-form",
				ui.text { `Configure Provider: {state.config_provider}`, weight = "semibold" },
				secret_field { id = "pr-key", value = state.form_api_key, placeholder = "API key (stored securely in provider_keys.json)", change = "form-key" },
				ui.row {
					gap = "small",
					ui.input { id = "pr-url", value = state.form_base_url, placeholder = "Base URL override (optional)", change = "form-url", grow = true },
					ui.input { id = "pr-model", value = state.form_model, placeholder = "Default model (optional)", change = "form-model", width = 220 },
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Key", icon = "check", variant = "primary", disabled = state.saving, msg = "save-key" },
					ui.button { "Cancel", variant = "outline", msg = "close-config" },
				},
			},
			state.show_custom and ui.column {
				class = "page-form",
				ui.text { "Add Custom OpenAI-Compatible Provider", weight = "semibold" },
				ui.row {
					gap = "small",
					ui.input { id = "pr-cname", value = state.custom_name, placeholder = "Provider name (e.g. my-vllm)", change = "custom-name", width = 200 },
					ui.input { id = "pr-curl", value = state.custom_url, placeholder = "https://api.example.com/v1", change = "custom-url", grow = true },
				},
				ui.row {
					gap = "small",
					secret_field { id = "pr-ckey", value = state.custom_key, placeholder = "API key (optional)", change = "custom-key" },
					ui.input { id = "pr-cmodel", value = state.custom_model, placeholder = "Default model ID", change = "custom-model", width = 220 },
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Adding…" else "Add Provider", icon = "plus", variant = "primary", disabled = state.saving, msg = "save-custom" },
					ui.button { "Cancel", variant = "outline", msg = "toggle-custom" },
				},
			},
			state.tab == "providers" and (#provider_cards > 0 and ui.column { gap = "small", table.unpack(provider_cards) } or ui.text { if state.loading then "Loading providers…" else "No providers available.", size = "small", tone = "muted" }),
			state.tab == "models" and ui.column {
				gap = "small",
				ui.input { id = "pr-mfilter", value = state.model_filter, placeholder = "Filter models by name or provider…", change = "model-filter" },
				#model_cards > 0 and ui.column { gap = "small", table.unpack(model_cards) }
					or ui.text { "No matching models.", size = "small", tone = "muted" },
			},
			state.tab == "local" and ui.column {
				gap = "normal",
				ui.row {
					gap = "small",
					ui.input { id = "pr-hf-q", value = state.hf_query, placeholder = "Search HuggingFace GGUF models…", change = "hf-query", submit = "hf-search", grow = true },
					ui.button { if state.hf_searching then "Searching…" else "Search HF", icon = "search", variant = "primary", disabled = state.hf_searching, msg = "hf-search" },
				},
				#hf_cards > 0 and ui.column { gap = "small", ui.text { "HuggingFace Results", weight = "semibold" }, table.unpack(hf_cards) },
				#local_cards > 0 and ui.column { gap = "small", ui.text { "Local Models", weight = "semibold" }, table.unpack(local_cards) }
					or ui.text { "No local llama.cpp models installed on this daemon.", size = "small", tone = "muted" },
			},
		}
	end,
}
