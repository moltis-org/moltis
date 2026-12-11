-- Channels workspace: declarative configuration for all Moltis messaging
-- channels (Telegram, Discord, Slack, Matrix, WhatsApp, Signal, MS Teams,
-- Nostr), Advanced JSON escape hatch, clear storage notice (data_dir()/moltis.db),
-- ownership retry, and Senders / OTP allowlist management.

type ChannelField = {
	key: string,
	label: string,
	placeholder: string,
	secret: boolean?,
}

type ChannelDef = {
	id: string,
	label: string,
	fields: { ChannelField },
	json_hint: string,
}

local CHANNEL_DEFS: { ChannelDef } = {
	{
		id = "telegram",
		label = "Telegram",
		fields = {
			{ key = "token", label = "Bot Token", placeholder = "123456:ABC-DEF…", secret = true },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
			{ key = "model", label = "Model Override", placeholder = "(optional)" },
		},
		json_hint = '{"allowlist": ["username"], "group_policy": "open"}',
	},
	{
		id = "discord",
		label = "Discord",
		fields = {
			{ key = "token", label = "Bot Token", placeholder = "Discord bot token", secret = true },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
			{ key = "model", label = "Model Override", placeholder = "(optional)" },
		},
		json_hint = '{"allowlist": ["user_id"], "mention_mode": "mention"}',
	},
	{
		id = "slack",
		label = "Slack",
		fields = {
			{ key = "bot_token", label = "Bot Token (xoxb-…)", placeholder = "xoxb-…", secret = true },
			{ key = "app_token", label = "App Token (xapp-…)", placeholder = "xapp-…", secret = true },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
		},
		json_hint = '{"allowlist": ["U12345"], "model": ""}',
	},
	{
		id = "matrix",
		label = "Matrix",
		fields = {
			{ key = "homeserver", label = "Homeserver URL", placeholder = "https://matrix.org" },
			{ key = "user_id", label = "User ID", placeholder = "@bot:matrix.org" },
			{ key = "access_token", label = "Access Token", placeholder = "syt_…", secret = true },
		},
		json_hint = '{"dm_policy": "allowlist", "allowlist": ["@you:matrix.org"]}',
	},
	{
		id = "whatsapp",
		label = "WhatsApp",
		fields = {
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
			{ key = "model", label = "Model Override", placeholder = "(optional)" },
		},
		json_hint = '{"allowlist": ["+15551234567"], "otp_self_approval": true}',
	},
	{
		id = "signal",
		label = "Signal",
		fields = {
			{ key = "phone_number", label = "Phone Number", placeholder = "+15551234567" },
			{ key = "api_url", label = "signal-cli URL", placeholder = "http://127.0.0.1:8080" },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
		},
		json_hint = '{"allowlist": ["+15551234567"]}',
	},
	{
		id = "msteams",
		label = "MS Teams",
		fields = {
			{ key = "app_id", label = "App ID", placeholder = "Microsoft App ID" },
			{ key = "app_password", label = "App Password", placeholder = "Client secret", secret = true },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
		},
		json_hint = '{"tenant_id": ""}',
	},
	{
		id = "nostr",
		label = "Nostr",
		fields = {
			{ key = "secret_key", label = "Secret Key (nsec / hex)", placeholder = "nsec1…", secret = true },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
		},
		json_hint = '{"relays": ["wss://relay.damus.io"]}',
	},
}

local function def_for(kind: string): ChannelDef
	for _, d in CHANNEL_DEFS do
		if d.id == kind then
			return d
		end
	end
	return CHANNEL_DEFS[1]
end

type State = {
	generation: number?,
	loading: boolean,
	channels: { any },
	-- Add / Edit form
	show_form: boolean,
	editing: boolean,
	form_type: string,
	form_account_id: string,
	form_fields: { [string]: string },
	advanced_json: string,
	saving: boolean,
	-- Senders / OTP allowlist drawer
	senders_channel: { type: string, account_id: string }?,
	senders: { any },
	senders_loading: boolean,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function initial_state(): State
	return {
		loading = false,
		channels = {},
		show_form = false,
		editing = false,
		form_type = "telegram",
		form_account_id = "default",
		form_fields = {},
		advanced_json = "",
		saving = false,
		senders_channel = nil,
		senders = {},
		senders_loading = false,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Channels",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, { rpc("channels.status", {}, "ch-status") }
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				state = initial_state()
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and #state.channels == 0 and not state.loading then
				state.loading = true
				return state, { rpc("channels.status", {}, "ch-status") }
			end
		elseif msg == "new-channel" then
			state.show_form = true
			state.editing = false
			state.form_type = "telegram"
			state.form_account_id = "default"
			state.form_fields = {}
			state.advanced_json = ""
			state.error = nil
		elseif type(msg) == "table" and msg.edit_channel then
			local ch = msg.edit_channel
			state.show_form = true
			state.editing = true
			state.form_type = ch.type or "telegram"
			state.form_account_id = ch.account_id or "default"
			state.form_fields = {}
			state.advanced_json = ""
			state.error = nil
		elseif msg == "cancel-form" then
			state.show_form = false
			state.editing = false
		elseif type(msg) == "table" and msg.pick_type then
			state.form_type = msg.pick_type
			state.form_fields = {}
		elseif type(msg) == "table" and msg.msg == "account-id" then
			state.form_account_id = msg.value or ""
		elseif type(msg) == "table" and type(msg.msg) == "table" and msg.msg.field then
			state.form_fields[msg.msg.field] = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "advanced-json" then
			state.advanced_json = msg.value or ""
		elseif msg == "save-channel" then
			local account_id = string.gsub(state.form_account_id, "^%s*(.-)%s*$", "%1")
			if account_id == "" then
				state.error = "Account ID is required"
				return state
			end
			local config: { [string]: any } = {}
			for k, v in state.form_fields do
				local trimmed = string.gsub(v, "^%s*(.-)%s*$", "%1")
				if trimmed ~= "" then
					config[k] = trimmed
				end
			end
			state.saving = true
			state.error = nil
			local method = if state.editing then "channels.update" else "channels.add"
			return state, {
				{
					to = "provider:moltis",
					msg = {
						rpc = method,
						params = { type = state.form_type, account_id = account_id, config = config },
						json_field = { key = "config", text = state.advanced_json },
						id = "ch-save",
					},
				},
			}
		elseif type(msg) == "table" and msg.remove_channel then
			return state, { rpc("channels.remove", msg.remove_channel, "ch-mutated") }
		elseif type(msg) == "table" and msg.retry_ownership then
			return state, { rpc("channels.retry_ownership", msg.retry_ownership, "ch-mutated") }
		elseif type(msg) == "table" and msg.open_senders then
			state.senders_channel = msg.open_senders
			state.senders = {}
			state.senders_loading = true
			return state, {
				rpc("channels.senders.list", {
					type = msg.open_senders.type,
					account_id = msg.open_senders.account_id,
				}, "ch-senders"),
			}
		elseif msg == "close-senders" then
			state.senders_channel = nil
			state.senders = {}
		elseif type(msg) == "table" and msg.approve_sender and state.senders_channel then
			return state, {
				rpc("channels.senders.approve", {
					type = state.senders_channel.type,
					account_id = state.senders_channel.account_id,
					identifier = msg.approve_sender,
					peer_id = msg.peer_id,
				}, "ch-sender-mutated"),
			}
		elseif type(msg) == "table" and msg.deny_sender and state.senders_channel then
			return state, {
				rpc("channels.senders.deny", {
					type = state.senders_channel.type,
					account_id = state.senders_channel.account_id,
					identifier = msg.deny_sender,
				}, "ch-sender-mutated"),
			}
		elseif type(msg) == "table" and msg.reply == "ch-status" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.channels = msg.data.channels or msg.data
			elseif not msg.ok then
				state.error = msg.error or "Failed to load channels"
			end
		elseif type(msg) == "table" and msg.reply == "ch-save" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.editing = false
				state.notice = "Channel saved to data_dir()/moltis.db"
				return state, { rpc("channels.status", {}, "ch-status") }
			else
				state.error = msg.error or "Failed to save channel"
			end
		elseif type(msg) == "table" and msg.reply == "ch-mutated" then
			if msg.ok then
				state.notice = "Channel updated"
				return state, { rpc("channels.status", {}, "ch-status") }
			else
				state.error = msg.error or "Channel action failed"
			end
		elseif type(msg) == "table" and msg.reply == "ch-senders" then
			state.senders_loading = false
			if msg.ok and type(msg.data) == "table" then
				state.senders = msg.data.senders or msg.data
			else
				state.error = msg.error or "Failed to load senders"
			end
		elseif type(msg) == "table" and msg.reply == "ch-sender-mutated" then
			if msg.ok and state.senders_channel then
				state.notice = "Sender allowlist updated"
				return state, {
					rpc("channels.senders.list", {
						type = state.senders_channel.type,
						account_id = state.senders_channel.account_id,
					}, "ch-senders"),
				}
			elseif not msg.ok then
				state.error = msg.error or "Sender action failed"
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
				ui.text { "Connect to a Moltis daemon to manage channels.", tone = "muted" },
			}
		end

		local def = def_for(state.form_type)
		local type_chips: { any } = {}
		for _, d in CHANNEL_DEFS do
			table.insert(
				type_chips,
				ui.button {
					d.label,
					small = true,
					variant = if state.form_type == d.id then "primary" else "outline",
					disabled = state.editing,
					msg = { pick_type = d.id },
				}
			)
		end

		local field_inputs: { any } = {}
		for _, f in def.fields do
			table.insert(
				field_inputs,
				ui.column {
					gap = "none",
					ui.text { f.label, size = "small", tone = "muted" },
					ui.input {
						id = `ch-field-{def.id}-{f.key}`,
						value = state.form_fields[f.key] or "",
						placeholder = f.placeholder,
						secret = f.secret == true,
						change = { field = f.key },
					},
				}
			)
		end

		local cards: { any } = {}
		for idx, ch in state.channels do
			local status = ch.status or (if ch.connected then "connected" else "disconnected")
			local tone = if status == "connected" or status == "running"
				then "success"
				elseif status == "error" or status == "failed" then "danger"
				else "warning"
			table.insert(
				cards,
				ui.column {
					key = string.sub(string.gsub(`ch_{idx}_{ch.type or ch.channel_type or ""}_{ch.account_id or ""}`, "[^%w_%-]", "_"), 1, 64),
					class = "page-card",
					gap = "small",
					ui.row {
						align = "center",
						gap = "small",
						ui.icon { name = "radio", size = "normal" },
						ui.column {
							grow = true,
							gap = "none",
							ui.row {
								align = "center",
								gap = "small",
								ui.text { ch.account_id or "default", weight = "semibold" },
								ui.row { class = "tag-pill", ui.text { ch.type or "channel", size = "small" } },
								ui.row { class = "tag-pill", state = tone, ui.text { status, size = "small" } },
							},
							ch.details and ui.text { ch.details, size = "small", tone = "muted", wrap = true },
							ch.error and ui.text { ch.error, size = "small", tone = "danger", wrap = true },
						},
						ui.button {
							"Senders & OTP",
							icon = "users",
							small = true,
							variant = "outline",
							msg = { open_senders = { type = ch.type, account_id = ch.account_id } },
						},
						ui.button {
							"Edit",
							icon = "pencil",
							small = true,
							variant = "outline",
							msg = { edit_channel = ch },
						},
						ch.ownership_conflict and ui.button {
							"Retry Ownership",
							small = true,
							variant = "outline",
							msg = { retry_ownership = { type = ch.type, account_id = ch.account_id } },
						},
						ui.button {
							icon = "trash-2",
							small = true,
							variant = "ghost",
							tooltip = "Remove channel",
							msg = { remove_channel = { type = ch.type, account_id = ch.account_id } },
						},
					},
				}
			)
		end

		local sender_rows: { any } = {}
		for _, s in state.senders do
			local ident = s.identifier or s.peer_id or s.id or ""
			local allowlist_id = s.username or ident
			local allowed = s.allowed == true or s.status == "approved"
			table.insert(
				sender_rows,
				ui.row {
					key = string.sub(string.gsub("snd_" .. tostring(ident), "[^%w_%-]", "_"), 1, 64),
					class = "page-card",
					align = "center",
					gap = "small",
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { s.sender_name or s.username or ident, weight = "medium" },
							ui.text { ident, size = "small", tone = "muted" },
							ui.row {
								class = "tag-pill",
								state = if allowed then "success" else "warning",
								ui.text { if allowed then "Approved" else (s.status or "Pending / OTP"), size = "small" },
							},
						},
						s.otp_pending and s.otp_pending.code and ui.text { `Pending OTP: {s.otp_pending.code}`, size = "small", tone = "muted" },
					},
					not allowed and ui.button { "Approve", icon = "check", small = true, variant = "primary", msg = { approve_sender = allowlist_id, peer_id = s.peer_id } },
					ui.button { "Deny / Revoke", icon = "x", small = true, variant = "outline", msg = { deny_sender = allowlist_id } },
				}
			)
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
					ui.text { "Channels", size = "title", weight = "semibold" },
					ui.text {
						"Connect messaging channels and manage sender allowlists/OTP. Settings are stored in data_dir()/moltis.db (not moltis.toml).",
						size = "small",
						tone = "muted",
						wrap = true,
					},
				},
				ui.button { "Add Channel", icon = "plus", variant = "primary", msg = "new-channel" },
				ui.button { icon = "rotate-cw", variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				class = "page-form",
				ui.text { if state.editing then `Edit {def.label}: {state.form_account_id}` else "Add Messaging Channel", weight = "semibold" },
				ui.row { gap = "small", wrap = true, table.unpack(type_chips) },
				ui.column {
					gap = "none",
					ui.text { "Account ID", size = "small", tone = "muted" },
					ui.input {
						id = "ch-account-id",
						value = state.form_account_id,
						placeholder = "default",
						disabled = state.editing,
						change = "account-id",
					},
				},
				ui.column { gap = "small", table.unpack(field_inputs) },
				ui.column {
					gap = "none",
					ui.text { "Advanced JSON Config (optional override / escape hatch)", size = "small", tone = "muted" },
					ui.input {
						id = "ch-adv-json",
						value = state.advanced_json,
						placeholder = def.json_hint,
						multiline = true,
						rows = 3,
						change = "advanced-json",
					},
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Channel", icon = "check", variant = "primary", disabled = state.saving, msg = "save-channel" },
					ui.button { "Cancel", variant = "outline", msg = "cancel-form" },
				},
			},
			state.senders_channel and ui.column {
				class = "page-form",
				ui.row {
					align = "center",
					ui.text { `Senders & OTP: {state.senders_channel.type} / {state.senders_channel.account_id}`, weight = "semibold" },
					ui.spacer(),
					ui.button { icon = "x", small = true, variant = "ghost", msg = "close-senders" },
				},
				state.senders_loading and ui.text { "Loading senders…", size = "small", tone = "muted" },
				not state.senders_loading and #sender_rows > 0 and ui.column { gap = "small", table.unpack(sender_rows) },
				not state.senders_loading and #sender_rows == 0 and ui.text { "No senders or pending OTP requests for this channel yet.", size = "small", tone = "muted" },
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or ui.text { if state.loading then "Loading channels…" else "No channels configured yet.", size = "small", tone = "muted" },
		}
	end,
}
