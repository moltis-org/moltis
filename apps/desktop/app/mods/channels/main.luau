-- Channels workspace: declarative configuration for all Moltis messaging
-- channels (Telegram, Discord, Slack, Matrix, WhatsApp, Signal, MS Teams,
-- Nostr), Advanced JSON escape hatch, clear storage notice (data_dir()/moltis.db),
-- ownership retry, and Senders / OTP allowlist management.

local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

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
	setup: string,
}

local CHANNEL_DEFS: { ChannelDef } = {
	{
		id = "telegram",
		setup = "Open BotFather and send /newbot, or use a bot you already own. Return here and paste its token.",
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
		setup = "Create a bot in the Discord Developer Portal, enable Message Content Intent and invite it to your server. Use its bot token here.",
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
		setup = "For Socket Mode, install the Slack app to your workspace and supply its bot token and app-level connections:write token. For Events API setup, use the server wizard.",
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
		setup = "Use a homeserver access token here, or open the server wizard for browser sign-in with OIDC.",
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
		setup = "Open the WhatsApp wizard and start pairing. Scan its QR code from Linked Devices on your phone.",
		label = "WhatsApp",
		fields = {
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
			{ key = "model", label = "Model Override", placeholder = "(optional)" },
		},
		json_hint = '{"allowlist": ["+15551234567"], "otp_self_approval": true}',
	},
	{
		id = "signal",
		setup = "Register or link your account in signal-cli. Enter the account and its HTTP daemon address as reachable from the selected Moltis server.",
		label = "Signal",
		fields = {
			{ key = "account", label = "Phone Number", placeholder = "+15551234567" },
			{ key = "http_url", label = "signal-cli URL", placeholder = "http://127.0.0.1:8080" },
			{ key = "dm_policy", label = "DM Policy", placeholder = "allowlist | open | disabled" },
		},
		json_hint = '{"allowlist": ["+15551234567"]}',
	},
	{
		id = "msteams",
		setup = "Register your Azure Bot and enable the Teams channel. Open the server wizard to configure the public HTTPS messaging endpoint.",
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
		setup = "Use the private key of your Nostr bot identity. Set its relays in Advanced JSON if needed.",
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
	skin_override: string?,
	generation: number?,
	server_id: string?,
	server_address: string?,
	loading: boolean,
	status_request: number,
	channels: { any },
	telegram_test: { account_id: string, bot: string, parameter: string }?,
	-- Add / Edit form
	show_form: boolean,
	editing: boolean,
	form_type: string,
	manager_username: string?,
	form_account_id: string,
	form_revision: number,
	form_fields: { [string]: string },
	advanced_json: string,
	reenter: { [string]: boolean },
	saving: boolean,
	-- Senders / OTP allowlist drawer
	senders_channel: { type: string, account_id: string }?,
	sender_request: number,
	senders: { any },
	senders_loading: boolean,
	notice: string?,
	error: string?,
}

type ChannelRequest = { generation: number?, status_request: number } | { generation: number?, sender_request: number, method: string }

local function rpc(state: State, method: string, params: any, id: string | ChannelRequest): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id, expected_generation = state.generation } }
end

local function status_rpc(state: State): any
	state.loading = true
	state.status_request += 1
	return rpc(state, "channels.status", {}, { generation = state.generation, status_request = state.status_request })
end

-- Two drawers on the same connection can have outstanding requests. Only
-- the latest request may populate the drawer or act on its displayed rows.
local function sender_rpc(state: State, method: string, params: any): any
	state.sender_request += 1
	state.senders_loading = true
	state.error = nil
	return rpc(state, method, params, {
		generation = state.generation,
		sender_request = state.sender_request,
		method = method,
	})
end

local function close_senders(state: State)
	state.senders_channel = nil
	state.senders = {}
	state.senders_loading = false
end

local function reset_fields(state: State)
	state.form_revision += 1
	state.manager_username = nil
	state.form_fields = {}
	state.advanced_json = ""
	state.reenter = {}
end

-- Invalidate queued editor changes as well as clearing the current inputs.
local function clear_private_fields(state: State)
	state.form_revision += 1
	for _, field in def_for(state.form_type).fields do
		if field.secret then
			if string.find(state.form_fields[field.key] or "", "%S") then state.reenter[field.key] = true end
			state.form_fields[field.key] = nil
		end
	end
	if string.find(state.advanced_json, "%S") then state.reenter["advanced-json"] = true end
	state.advanced_json = ""
end

local function needs_reentry(state: State): boolean
	for key in state.reenter do
		local text = if key == "advanced-json" then state.advanced_json else state.form_fields[key]
		if not text or not string.find(text, "%S") then return true end
	end
	return false
end

local function initial_state(): State
	return {
		loading = false,
		status_request = 0,
		channels = {},
		show_form = false,
		editing = false,
		form_type = "telegram",
		form_account_id = "default",
		form_revision = 0,
		form_fields = {},
		advanced_json = "",
		reenter = {},
		saving = false,
		senders_channel = nil,
		sender_request = 0,
		senders = {},
		senders_loading = false,
		notice = nil,
		error = nil,
	}
end

local function telegram_bot(ch: any): string?
	if ch.type ~= "telegram" or ch.status ~= "connected" or type(ch.account_id) ~= "string" or ch.account_id == ""
		or type(ch.details) ~= "string" or ch.details == "Bot: @unknown" then
		return nil
	end
	return string.match(ch.details, "^Bot: @([%w_]+)$")
end

local function start_parameter(ch: any): string?
	local parameter = type(ch.extra) == "table" and ch.extra.start_parameter
	if type(parameter) == "string" and #parameter == 39 and string.match(parameter, "^moltis_%x+$") then
		return parameter
	end
	return nil
end

return mod {
	title = "Channels",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.generation ~= nil and msg.generation ~= state.generation then
			return state
		end
		if type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		end
		if type(msg) == "table" and msg.test_telegram then
			for _, ch in state.channels do
				local bot = telegram_bot(ch)
				local parameter = start_parameter(ch)
				if ch.account_id == msg.test_telegram and bot and bot == msg.bot and parameter and parameter == msg.parameter then
					state.telegram_test = { account_id = ch.account_id, bot = bot, parameter = parameter }
					return state, { { to = "app:open", msg = "https://t.me/" .. bot .. "?start=" .. parameter } }
				end
			end
			return state
		elseif msg == "load" then
			state.error = nil
			return state, { status_rpc(state) }
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			local server = msg.value and msg.value.active_server
			if not server or not msg.value.connected or state.generation ~= msg.value.generation
				or state.server_id ~= server.id or state.server_address ~= server.address then
				-- Reconnecting to the same server can reuse a generation. Never
				-- reuse an editor revision or request ID from the discarded form.
				local previous = state
				state = initial_state()
				state.skin_override = previous.skin_override
				state.form_revision = previous.form_revision + 1
				state.status_request = previous.status_request + 1
				state.sender_request = previous.sender_request + 1
				if not server or not msg.value.connected then return state end
				state.generation = msg.value.generation
				state.server_id = server.id
				state.server_address = server.address
			end
			if #state.channels == 0 and not state.loading then
				return state, { status_rpc(state) }
			end
		elseif type(msg) == "table" and msg.action == "new-channel" and not state.saving then
			state.show_form = true
			state.editing = false
			state.form_type = def_for(msg.setup_type or "telegram").id
			state.form_account_id = ""
			reset_fields(state)
			state.error = nil
		elseif type(msg) == "table" and msg.edit_channel and not state.saving then
			local ch = msg.edit_channel
			state.show_form = true
			state.editing = true
			state.form_type = ch.type or "telegram"
			state.form_account_id = ch.account_id or "default"
			reset_fields(state)
			state.error = nil
		elseif msg == "cancel-form" or msg == "choose-server" or msg == "leave-workspace" then
			reset_fields(state)
			state.show_form = false
			state.editing = false
			state.saving = false
			state.error = nil
			if msg ~= "cancel-form" then close_senders(state) end
			if msg == "choose-server" then
				return state, { { to = "settings-window", msg = { page = "servers" } } }
			end
		elseif type(msg) == "table" and msg.pick_type and state.show_form and not state.editing and not state.saving then
			state.form_type = msg.pick_type
			reset_fields(state)
			state.error = nil
		elseif msg == "use-manager" then
			state.manager_username = ""
		elseif type(msg) == "table" and msg.msg == "manager-username" then
			state.manager_username = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "account-id" and state.show_form and not state.editing and not state.saving then
			local account = msg.value or ""
			if account ~= state.form_account_id then
				clear_private_fields(state)
				state.form_account_id = account
				state.error = if needs_reentry(state) then "Account changed. Re-enter private values for this account." else nil
			end
		elseif type(msg) == "table" and msg.field and state.show_form and not state.saving then
			if msg.generation ~= state.generation or msg.revision ~= state.form_revision then return state end
			if msg.field == "advanced-json" then
				state.advanced_json = msg.value or ""
			else
				state.form_fields[msg.field] = msg.value or ""
			end
			if not needs_reentry(state) then state.error = nil end
		elseif type(msg) == "table" and msg.action == "save-channel" and state.show_form and not state.saving then
			if msg.revision ~= state.form_revision or needs_reentry(state) then return state end
			local account_id = string.gsub(state.form_account_id, "^%s*(.-)%s*$", "%1")
			if account_id == "" then
				clear_private_fields(state)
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
			local advanced = state.advanced_json
			clear_private_fields(state)
			local method = if state.editing then "channels.update" else "channels.add"
			return state, {
				{
					to = "provider:moltis",
					msg = {
						rpc = method,
						expected_generation = state.generation,
						params = { type = state.form_type, account_id = account_id, config = config },
						json_field = { key = "config", text = advanced },
						id = { generation = state.generation, saved_form = state.form_revision },
					},
				},
			}
		elseif type(msg) == "table" and msg.remove_channel then
			return state, { rpc(state, "channels.remove", msg.remove_channel, "ch-mutated") }
		elseif type(msg) == "table" and msg.retry_ownership then
			return state, { rpc(state, "channels.retry_ownership", msg.retry_ownership, "ch-mutated") }
		elseif type(msg) == "table" and msg.open_senders then
			state.senders_channel = msg.open_senders
			state.senders = {}
			state.notice = nil
			return state, { sender_rpc(state, "channels.senders.list", msg.open_senders) }
		elseif msg == "close-senders" then
			close_senders(state)
		elseif type(msg) == "table" and (msg.approve_sender or msg.deny_sender) and state.senders_channel then
			if msg.sender_request ~= state.sender_request or state.senders_loading then return state end
			local method = if msg.approve_sender then "channels.senders.approve" else "channels.senders.deny"
			return state, { sender_rpc(state, method, {
				type = state.senders_channel.type,
				account_id = state.senders_channel.account_id,
				identifier = msg.approve_sender or msg.deny_sender,
				peer_id = msg.peer_id,
			}) }
		elseif type(msg) == "table" and type(msg.reply) == "table" and msg.reply.status_request then
			if msg.reply.generation ~= state.generation or msg.reply.status_request ~= state.status_request then
				return state
			end
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.channels = msg.data.channels or msg.data
				local requests = {}
				for _, ch in state.channels do
					if ch.type and ch.account_id and (ch.pending_count or 0) > 0 then
						table.insert(requests, { type = ch.type, account_id = ch.account_id, count = ch.pending_count })
					end
				end
				local n = #state.channels
				return state, {
					{ to = "sidebar", msg = { requests = requests, generation = state.generation } },
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "channels",
								active = n > 0,
								badge = if n > 0 then `{n} on` else nil,
								tone = if n > 0 then "live" else "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load channels"
			end
		elseif type(msg) == "table" and type(msg.reply) == "table" and msg.reply.saved_form then
			if not state.saving or msg.reply.generation ~= state.generation or msg.reply.saved_form ~= state.form_revision then
				return state
			end
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.editing = false
				reset_fields(state)
				state.notice = "Channel configuration accepted"
				return state, { status_rpc(state) }
			else
				state.error = if needs_reentry(state) then "Save failed. Re-enter the private fields and any advanced JSON to retry."
					else msg.error or "Failed to save channel"
			end
		elseif type(msg) == "table" and msg.reply == "ch-mutated" then
			if msg.ok then
				state.notice = "Channel updated"
				return state, { status_rpc(state) }
			else
				state.error = msg.error or "Channel action failed"
			end
		elseif type(msg) == "table" and type(msg.reply) == "table" and msg.reply.sender_request then
			if not state.senders_channel or msg.reply.generation ~= state.generation or msg.reply.sender_request ~= state.sender_request then
				return state
			end
			state.senders_loading = false
			if not msg.ok then
				state.error = msg.error or "Sender request failed"
			elseif msg.reply.method == "channels.senders.list" then
				if type(msg.data) == "table" then
					state.senders = msg.data.senders or msg.data
				else
					state.error = "Failed to load senders"
				end
			else
				state.notice = "Sender allowlist updated"
				state.senders = {}
				return state, { sender_rpc(state, "channels.senders.list", state.senders_channel), status_rpc(state) }
			end
		end
	end,

	view = function(state: State, app: any)
		local connected = app.moltis and app.moltis.connected == true
		local server = app.moltis and app.moltis.active_server
		local choose_server = ui.button { "Choose server", msg = "choose-server" }
		if not connected or not server then
			return ui.column {
				class = "page-shell",
				grow = true,
				align = "center",
				justify = "center",
				ui.text { "Connect to a Moltis daemon to manage channels.", tone = "muted" },
				choose_server,
			}
		end

		local def = def_for(state.form_type)
		local web_url = app.moltis.web_url
		local web_pairing = not state.editing and def.id == "whatsapp" and not app.moltis.demo
		local manager = string.match(state.manager_username or "", "^%s*@?([%w_]+)%s*$")
		local valid_manager = manager and #manager >= 5 and #manager <= 32
		local type_chips: { any } = {}
		for _, d in CHANNEL_DEFS do
			table.insert(
				type_chips,
				ui.button {
					d.label,
					small = true,
					variant = if state.form_type == d.id then "primary" else "outline",
					disabled = state.editing or state.saving,
					msg = { generation = app.moltis.generation, pick_type = d.id },
				}
			)
		end

		local field_inputs: { any } = {}
		for _, f in def.fields do
			local value = state.form_fields[f.key] or ""
			table.insert(
				field_inputs,
				ui.column {
					key = `ch-{def.id}-{f.key}`,
					gap = "none",
					ui.text { f.label, size = "small", tone = "muted" },
					ui.input {
						-- Inspection reads both named live editors and bound values.
						-- Only bind an empty value when clearing a private editor.
						id = if f.secret then nil else `ch-field-{def.id}-{f.key}`,
						value = if f.secret and value ~= "" then nil else value,
						disabled = state.saving,
						placeholder = f.placeholder,
						secret = f.secret == true,
						change = { field = f.key, generation = state.generation, revision = state.form_revision },
					},
				}
			)
		end

		local cards: { any } = {}
		for idx, ch in state.channels do
			local status = ch.status or (if ch.connected then "connected" else "disconnected")
			local bot = telegram_bot(ch)
			local parameter = bot and start_parameter(ch)
			local test = state.telegram_test
			local receipt = nil
			if bot and parameter and test and test.account_id == ch.account_id and test.bot == bot then
				receipt = if ch.extra.received_start == test.parameter
					then "Start received on " .. server.name .. ". Check Senders & OTP, then send a test message and confirm the reply in Telegram."
					elseif parameter == test.parameter then "Press Start in Telegram, then refresh Channels to check delivery."
					else "This check has expired or the bot has restarted. Open a fresh link."
			end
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
							bot and not receipt and ui.text {
								if parameter then "Open the bot and press Start to check delivery to this server."
									else "Send a DM. If prompted, open Senders & OTP and reply with the code. Send a test message and check the reply in Telegram.",
								size = "small", wrap = true,
							},
							bot and (if parameter then ui.button {
								"Message @" .. bot, small = true,
								msg = { generation = app.moltis.generation, test_telegram = ch.account_id, bot = bot, parameter = parameter },
							} else ui.button { "Message @" .. bot, small = true, to = "app:open", msg = "https://t.me/" .. bot }),
							receipt and ui.text { receipt, size = "small", wrap = true },
							ch.error and ui.text { ch.error, size = "small", tone = "danger", wrap = true },
						},
						ui.button {
							"Senders & OTP",
							icon = "users",
							small = true,
							variant = "outline",
							msg = { generation = app.moltis.generation, open_senders = { type = ch.type, account_id = ch.account_id } },
						},
						ui.button {
							"Edit",
							icon = "pencil",
							small = true,
							variant = "outline",
							msg = { generation = app.moltis.generation, edit_channel = { type = ch.type, account_id = ch.account_id } },
						},
						ch.ownership_conflict and ui.button {
							"Retry Ownership",
							small = true,
							variant = "outline",
							msg = { generation = app.moltis.generation, retry_ownership = { type = ch.type, account_id = ch.account_id } },
						},
						ui.button {
							icon = "trash-2",
							small = true,
							variant = "ghost",
							tooltip = "Remove channel",
							msg = { generation = app.moltis.generation, remove_channel = { type = ch.type, account_id = ch.account_id } },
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
					not allowed and ui.button { "Approve", icon = "check", small = true, variant = "primary", msg = { generation = app.moltis.generation, sender_request = state.sender_request, approve_sender = allowlist_id, peer_id = s.peer_id } },
					ui.button { "Deny / Revoke", icon = "x", small = true, variant = "outline", msg = { generation = app.moltis.generation, sender_request = state.sender_request, deny_sender = allowlist_id } },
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
				title = "Channels",
				description = `{server.name} · {server.address} — Connect messaging channels and manage sender allowlists/OTP. Stored in data_dir()/moltis.db (not moltis.toml).`,
				icon = "radio",
				color = "#9333ea",
				gradient = "180deg, #a855f7, #7e22ce",
				skin = skin,
				choose_server,
				ui.button { "Add to " .. server.name, icon = "plus", small = true, variant = "primary", disabled = state.saving, msg = { action = "new-channel", generation = app.moltis.generation } },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				key = "channel-form",
				class = "page-form",
				ui.text { if state.editing then `Edit {def.label}: {state.form_account_id}` else "Add Messaging Channel", weight = "semibold" },
				ui.row { gap = "small", wrap = true, table.unpack(type_chips) },
				not state.editing and ui.text { def.setup, size = "small", wrap = true },
				not state.editing and def.id == "telegram" and ui.button { "Open BotFather", to = "app:open", msg = "https://t.me/BotFather" },
				not state.editing and def.id == "telegram" and (if state.manager_username == nil
					then ui.button { "Use my manager bot", small = true, msg = "use-manager" }
					else ui.column {
						ui.text { "Enter a manager bot you operate. It can retrieve the new bot’s token. Enable bot management in BotFather first.", size = "small", wrap = true },
						ui.input { id = "ch-manager", value = state.manager_username, placeholder = "@manager_bot", change = "manager-username" },
						ui.button {
							"Create managed bot in Telegram", disabled = not valid_manager, to = "app:open",
							msg = if valid_manager then "https://t.me/newbot/" .. manager else "",
						},
						ui.text { "After creation, return here with the new bot’s token. Keep the manager token on your server.", size = "small", wrap = true },
					}),
				not state.editing and web_url and def.id ~= "telegram" and ui.button {
					"Open " .. def.label .. " wizard on " .. server.name, to = "app:open", msg = web_url .. "/settings/channels?connect=" .. def.id,
				},
				not web_pairing and ui.column {
					gap = "none",
					ui.text { "Account ID", size = "small", tone = "muted" },
					ui.input {
						id = "ch-account-id",
						value = state.form_account_id,
						placeholder = "default",
						disabled = state.editing or state.saving,
						change = "account-id",
					},
				},
				not web_pairing and ui.column { key = "channel-fields", gap = "small", table.unpack(field_inputs) },
				not web_pairing and ui.column {
					key = "channel-advanced",
					gap = "none",
					ui.text { "Advanced JSON (optional, paste on one line)", size = "small", tone = "muted" },
					ui.input {
						secret = true,
						disabled = state.saving,
						value = if state.advanced_json == "" then "" else nil,
						placeholder = def.json_hint,
						change = { field = "advanced-json", generation = state.generation, revision = state.form_revision },
					},
				},
				ui.row {
					gap = "small",
					not web_pairing and ui.button {
						if state.saving then "Saving…" else "Save Channel",
						icon = "check",
						variant = "primary",
						disabled = state.saving or needs_reentry(state),
						msg = { action = "save-channel", generation = app.moltis.generation, revision = state.form_revision },
					},
					ui.button { "Cancel", variant = "outline", disabled = state.saving, msg = "cancel-form" },
				},
			},
			state.senders_channel and ui.column {
				class = "page-form",
				ui.row {
					align = "center",
					ui.text { `Senders & OTP: {state.senders_channel.type} / {state.senders_channel.account_id}`, weight = "semibold" },
					ui.spacer(),
					ui.button { "Refresh senders", small = true, disabled = state.senders_loading, msg = { generation = app.moltis.generation, open_senders = state.senders_channel } },
					ui.button { icon = "x", small = true, variant = "ghost", msg = "close-senders" },
				},
				state.senders_loading and ui.text { "Loading senders…", size = "small", tone = "muted" },
				not state.senders_loading and #sender_rows > 0 and ui.column { gap = "small", table.unpack(sender_rows) },
				not state.senders_loading and #sender_rows == 0 and ui.text { "No senders or pending OTP requests for this channel yet.", size = "small", tone = "muted" },
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or settings_empty {
					icon = "radio",
					skin = skin,
					title = if state.loading then "Loading channels…" else "No channels configured yet",
					description = "Add Telegram, Discord, Slack, Matrix, WhatsApp, Signal, MS Teams, or Nostr.",
				},
		}
	end,
}
