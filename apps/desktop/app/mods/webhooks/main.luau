-- Webhooks workspace: manage inbound webhook endpoints, auth modes (HMAC,
-- Bearer, GitHub, Stripe, Linear, GitLab, static header), and inspect recent
-- webhook deliveries and payloads.

local secret_field = use "secret-field"
local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	loading: boolean,
	webhooks: { any },
	profiles: { any },
	show_form: boolean,
	editing_id: string?,
	form_name: string,
	form_desc: string,
	form_profile: string,
	form_auth_mode: string,
	form_secret: string,
	form_session_mode: string,
	form_prompt_suffix: string,
	saving: boolean,
	-- Deliveries inspector
	deliveries_id: string?,
	deliveries: { any },
	deliveries_loading: boolean,
	notice: string?,
	error: string?,
}

local AUTH_MODES: { string } = { "none", "bearer", "github_hmac_sha256", "stripe_webhook_signature", "linear_webhook_signature", "gitlab_token", "static_header" }

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		rpc("webhooks.list", {}, "wh-list"),
		rpc("webhooks.profiles", {}, "wh-profiles"),
	}
end

local function initial_state(): State
	return {
		loading = false,
		webhooks = {},
		profiles = {},
		show_form = false,
		editing_id = nil,
		form_name = "",
		form_desc = "",
		form_profile = "generic",
		form_auth_mode = "bearer",
		form_secret = "",
		form_session_mode = "per_delivery",
		form_prompt_suffix = "",
		saving = false,
		deliveries_id = nil,
		deliveries = {},
		deliveries_loading = false,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Webhooks",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, load_all()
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
			if msg.value and msg.value.connected and #state.webhooks == 0 and not state.loading then
				state.loading = true
				return state, load_all()
			end
		elseif msg == "new-webhook" then
			state.show_form = true
			state.editing_id = nil
			state.form_name = ""
			state.form_desc = ""
			state.form_profile = "generic"
			state.form_auth_mode = "bearer"
			state.form_secret = ""
			state.form_session_mode = "per_delivery"
			state.form_prompt_suffix = ""
		elseif msg == "cancel-form" then
			state.show_form = false
			state.editing_id = nil
		elseif type(msg) == "table" and msg.pick_auth then
			state.form_auth_mode = msg.pick_auth
		elseif type(msg) == "table" and msg.pick_profile then
			state.form_profile = msg.pick_profile
		elseif type(msg) == "table" and msg.msg == "form-name" then
			state.form_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-desc" then
			state.form_desc = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-secret" then
			state.form_secret = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-suffix" then
			state.form_prompt_suffix = msg.value or ""
		elseif msg == "save-webhook" then
			if state.form_name == "" then
				state.error = "Webhook name is required"
				return state
			end
			local params: { [string]: any } = {
				name = state.form_name,
				description = if state.form_desc ~= "" then state.form_desc else nil,
				authMode = state.form_auth_mode,
				sessionMode = state.form_session_mode,
				systemPromptSuffix = if state.form_prompt_suffix ~= "" then state.form_prompt_suffix else nil,
			}
			if not state.editing_id then
				params.sourceProfile = state.form_profile
			end
			if state.form_secret ~= "" and state.form_auth_mode ~= "none" then
				if state.form_auth_mode == "static_header" then
					params.authConfig = { header = "X-Webhook-Secret", value = state.form_secret }
				elseif state.form_auth_mode == "bearer" or state.form_auth_mode == "gitlab_token" then
					params.authConfig = { token = state.form_secret }
				else
					params.authConfig = { secret = state.form_secret }
				end
			end
			state.saving = true
			state.error = nil
			local method = if state.editing_id then "webhooks.update" else "webhooks.create"
			local rpc_params = if state.editing_id then { id = state.editing_id, patch = params } else params
			return state, { rpc(method, rpc_params, "wh-saved") }
		elseif type(msg) == "table" and msg.toggle_webhook then
			return state, { rpc("webhooks.update", { id = msg.toggle_webhook, patch = { enabled = msg.enabled } }, "wh-mutated") }
		elseif type(msg) == "table" and msg.delete_webhook then
			return state, { rpc("webhooks.delete", { id = msg.delete_webhook }, "wh-mutated") }
		elseif type(msg) == "table" and msg.inspect_deliveries then
			if state.deliveries_id == msg.inspect_deliveries then
				state.deliveries_id = nil
				state.deliveries = {}
			else
				state.deliveries_id = msg.inspect_deliveries
				state.deliveries = {}
				state.deliveries_loading = true
				return state, { rpc("webhooks.deliveries", { webhookId = msg.inspect_deliveries, limit = 30, offset = 0 }, "wh-deliveries") }
			end
		elseif type(msg) == "table" and msg.reply == "wh-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.webhooks = msg.data.webhooks or msg.data
				local on = 0
				for _, w in state.webhooks do
					if type(w) == "table" and w.enabled ~= false then
						on += 1
					end
				end
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "webhooks",
								active = on > 0,
								badge = if on > 0 then `{on} on` else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load webhooks"
			end
		elseif type(msg) == "table" and msg.reply == "wh-profiles" then
			if msg.ok and type(msg.data) == "table" then
				state.profiles = msg.data.profiles or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "wh-saved" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.editing_id = nil
				state.notice = "Webhook saved"
				return state, load_all()
			else
				state.error = msg.error or "Failed to save webhook"
			end
		elseif type(msg) == "table" and msg.reply == "wh-mutated" then
			if msg.ok then
				state.notice = "Webhooks updated"
				return state, load_all()
			else
				state.error = msg.error or "Webhook action failed"
			end
		elseif type(msg) == "table" and msg.reply == "wh-deliveries" then
			state.deliveries_loading = false
			if msg.ok and type(msg.data) == "table" then
				state.deliveries = msg.data.deliveries or msg.data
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
				ui.text { "Connect to a Moltis daemon to manage webhooks.", tone = "muted" },
			}
		end

		local auth_chips: { any } = {}
		for _, mode in AUTH_MODES do
			local label = if mode == "github_hmac_sha256" then "GitHub" elseif mode == "stripe_webhook_signature" then "Stripe" elseif mode == "linear_webhook_signature" then "Linear" else mode
			table.insert(auth_chips, ui.button { label, small = true, variant = if state.form_auth_mode == mode then "primary" else "outline", msg = { pick_auth = mode } })
		end

		local cards: { any } = {}
		for _, wh in state.webhooks do
			local enabled = wh.enabled ~= false
			local showing = state.deliveries_id == wh.id
			local del_rows: { any } = {}
			if showing then
				for _, d in state.deliveries do
					table.insert(del_rows, ui.row {
						key = tostring(d.id or ""),
						class = "code-box",
						align = "center",
						gap = "small",
						ui.row {
							class = "tag-pill",
							state = if d.status == "completed" or d.status == "accepted" then "success" else "warning",
							ui.text { d.status or "delivery", size = "small" },
						},
						ui.text { d.eventType or d.event_type or d.id or "", size = "small", truncate = true },
					})
				end
			end
			table.insert(cards, ui.column {
				key = wh.id or wh.name,
				class = "page-card",
				gap = "small",
				ui.row {
					align = "center",
					gap = "small",
					ui.icon { name = "webhook", size = "normal" },
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { wh.name or wh.id, weight = "semibold" },
							ui.row { class = "tag-pill", state = if enabled then "success" else "warning", ui.text { if enabled then "Active" else "Disabled", size = "small" } },
							wh.authMode and ui.row { class = "tag-pill", ui.text { wh.authMode, size = "small" } },
							wh.sourceProfile and ui.row { class = "tag-pill", ui.text { wh.sourceProfile, size = "small" } },
						},
						wh.publicKey and ui.text { `/api/webhooks/ingest/{wh.publicKey}`, size = "small", tone = "muted" },
						wh.description and ui.text { wh.description, size = "small", tone = "muted", wrap = true },
					},
					ui.button { if showing then "Hide Deliveries" else "Deliveries", icon = "inbox", small = true, variant = "outline", msg = { inspect_deliveries = wh.id } },
					ui.button { if enabled then "Disable" else "Enable", small = true, variant = "ghost", msg = { toggle_webhook = wh.id, enabled = not enabled } },
					ui.button { icon = "trash-2", small = true, variant = "ghost", msg = { delete_webhook = wh.id } },
				},
				showing and state.deliveries_loading and ui.text { "Loading deliveries…", size = "small", tone = "muted" },
				showing and not state.deliveries_loading and #del_rows > 0 and ui.column { gap = "small", table.unpack(del_rows) },
				showing and not state.deliveries_loading and #del_rows == 0 and ui.text { "No deliveries recorded yet.", size = "small", tone = "muted" },
			})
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
				title = "Webhooks",
				description = "Inbound HTTP webhooks that trigger agent runs with signature verification and delivery logs.",
				icon = "webhook",
				color = "#db2777",
				gradient = "180deg, #f472b6, #be185d",
				skin = skin,
				ui.button { "New Webhook", icon = "plus", small = true, variant = "primary", msg = "new-webhook" },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				class = "page-form",
				ui.text { "Create Inbound Webhook", weight = "semibold" },
				ui.input { id = "wh-name", value = state.form_name, placeholder = "Webhook name (e.g. GitHub PRs)", change = "form-name" },
				ui.input { id = "wh-desc", value = state.form_desc, placeholder = "Description (optional)", change = "form-desc" },
				ui.text { "Authentication mode:", size = "small", tone = "muted" },
				ui.row { gap = "small", wrap = true, table.unpack(auth_chips) },
				state.form_auth_mode ~= "none" and secret_field {
					id = "wh-secret",
					value = state.form_secret,
					placeholder = "Secret or Bearer token",
					change = "form-secret",
				},
				ui.input {
					id = "wh-suffix",
					value = state.form_prompt_suffix,
					placeholder = "System prompt instructions for handling deliveries (optional)",
					multiline = true,
					rows = 3,
					change = "form-suffix",
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Webhook", icon = "check", variant = "primary", disabled = state.saving, msg = "save-webhook" },
					ui.button { "Cancel", variant = "outline", msg = "cancel-form" },
				},
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or settings_empty {
					icon = "webhook",
					skin = skin,
					title = if state.loading then "Loading webhooks…" else "No webhooks configured yet",
					description = "Create an inbound webhook endpoint to trigger agent turns from GitHub, Stripe, Linear, or custom HTTP POSTs.",
				},
		}
	end,
}
