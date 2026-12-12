-- Main Chat workspace: renders the active Moltis session with Moonframe's
-- `agent-chat` component (ACP-style folded tool groups, thinking disclosures,
-- streaming markdown, exec approval cards, model picker, context usage), a
-- rich session header (rename, agent switcher, branch/fork, compact, clear,
-- share, raw prompt/context inspector, delete), and native Onboarding /
-- Local Daemon / TLS TOFU / Sign-in flows.

local agent_chat = use "agent-chat"
local dropdown = use "dropdown"

type GuestTurn = {
	token: string,
	binding: any,
	revision: number,
	generation: string,
	boot: string,
	checking: boolean,
	blocked: boolean,
}

type State = {
	guest_turn: GuestTurn?,
	guest_draft: string?,
	guest_editor: number,
	consumed_turn: string?,
	generation: number?,
	server_id: string?,
	password: string,
	api_key: string,
	auth_tab: string,
	-- Session header controls
	renaming: boolean,
	rename_draft: string,
	confirm_delete: boolean,
	agent_menu_open: boolean,
	agents: { any },
	agents_loaded: boolean,
	-- Context / raw prompt inspector drawer
	inspector_open: boolean,
	inspector_tab: string,
	inspector_loading: boolean,
	raw_prompt: string?,
	full_context: string?,
	-- Share link / transient feedback
	share_url: string?,
	web_url: string?,
	session_key: string?,
	notice: string?,
	error: string?,
}

local function service_action(m: any, action: string): any
	return {
		[action .. "_local_daemon"] = true,
		generation = m.generation,
		server_id = m.active_server and m.active_server.id,
	}
end

local function onboarding_view(m: any, phase: any, is_mac: boolean): any
	local allows_local = m.allows_local == true and not m.demo
		and ((not m.active_server and phase.kind == "onboarding") or (m.active_server and m.active_server.is_local))
	local starting = phase.starting == true
	local unavailable = phase.can_install == false
	local recovering = phase.error ~= nil or unavailable
	local title = "Where should Moltis run?"
	local detail = "Moltis runs in the background, even when you close this app. Once it starts, choose a model to chat."
	if not allows_local then
		title = "Connect to a Moltis Server"
		detail = "Connect to a server over HTTPS, your local network, or an SSH tunnel."
	elseif starting then
		title = "Starting Moltis…"
		detail = "Chat will open as soon as the local service is ready."
	elseif recovering then
		title = "Couldn’t connect to Moltis"
		detail = if unavailable
			then "Install the All-in-One app or connect to a remote server."
			else "Retry checks for a running service first. If it’s still offline, you can start it again."
	end

	return ui.column {
		grow = true,
		align = "center",
		justify = "center",
		padding = "large",
		ui.column {
			class = "center-card",
			width = 480,
			gap = "normal",
			ui.row {
				align = "center",
				gap = "small",
				ui.icon { name = if starting then "loader-circle" else "bot", size = "large", spin = starting },
				ui.text { title, size = "large", weight = "semibold" },
			},
			ui.text { detail, tone = "muted", wrap = true },
			phase.error and ui.column {
				class = "error-box",
				ui.text { phase.error, size = "small", wrap = true },
			},
			not starting and ui.row {
				gap = "small",
				wrap = true,
				allows_local and not recovering and ui.button {
					if is_mac then "Use this Mac" else "Use this computer",
					icon = "cpu",
					variant = "primary",
					to = "provider:moltis",
					msg = service_action(m, if phase.kind == "onboarding" then "install" else "start"),
				},
				allows_local and recovering and ui.button {
					"Retry",
					icon = "rotate-cw",
					variant = "primary",
					to = "provider:moltis",
					msg = { retry = true, expected_generation = m.generation },
				},
				ui.button {
					if allows_local then "Connect to Remote Server" else "Add Remote Server",
					icon = "globe",
					variant = if allows_local then "outline" else "primary",
					to = "shell",
					msg = { page = "servers" },
				},
				ui.button {
					"Try Demo Mode",
					icon = "sparkles",
					variant = "ghost",
					to = "provider:moltis",
					msg = { enter_demo = true },
				},
			},
		},
	}
end

local function untrusted_cert_view(m: any, phase: any): any
	local server = m and m.active_server
	local changed = phase.changed == true
	return ui.column {
		grow = true,
		align = "center",
		justify = "center",
		padding = "large",
		ui.column {
			class = "center-card",
			width = 520,
			gap = "normal",
			ui.row {
				align = "center",
				gap = "small",
				ui.icon { name = if changed then "shield-alert" else "shield", size = "large" },
				ui.text {
					if changed then "Server Certificate Changed" else "Verify Server Certificate",
					size = "large",
					weight = "semibold",
				},
			},
			ui.text {
				if changed
					then "The TLS certificate presented by " .. (server and server.address or "this server") .. " does not match the fingerprint previously pinned. Verify before trusting."
					else "Compare this SHA-256 certificate fingerprint with your Moltis daemon before connecting:",
				tone = "muted",
				wrap = true,
			},
			ui.column {
				class = "fingerprint-box",
				ui.text { phase.fingerprint or "", size = "small", wrap = true },
			},
			ui.row {
				gap = "small",
				ui.button {
					"Trust & Connect",
					icon = "shield-check",
					variant = "primary",
					to = "provider:moltis",
					msg = { trust_certificate = phase.fingerprint, server_id = phase.server_id, generation = phase.generation },
				},
				ui.button {
					"Choose Another Server",
					variant = "outline",
					to = "shell",
					msg = { page = "servers" },
				},
			},
		},
	}
end

-- Named inputs and bound text are both readable by the view inspector.
-- Keep credentials in the masked editor and only send a value to reset it.
local function needs_login_view(state: State, m: any, phase: any): any
	local server = m and m.active_server
	local busy = phase.busy == true
	local can_password = not phase.status or phase.status.has_password ~= false
	local show_key = state.auth_tab == "key" or not can_password
	return ui.column {
		grow = true,
		align = "center",
		justify = "center",
		padding = "large",
		ui.column {
			class = "center-card",
			width = 460,
			gap = "normal",
			ui.row {
				align = "center",
				gap = "small",
				ui.icon { name = "lock", size = "large" },
				ui.text { "Sign in to " .. (server and server.name or "Moltis"), size = "large", weight = "semibold" },
			},
			ui.text {
				"Your password is used once to mint a scoped API key stored securely in your system keychain.",
				size = "small",
				tone = "muted",
				wrap = true,
			},
			can_password and ui.row {
				gap = "small",
				ui.button {
					"Password",
					small = true,
					variant = if not show_key then "primary" else "ghost",
					msg = { auth_tab = "password" },
				},
				ui.button {
					"API Key",
					small = true,
					variant = if show_key then "primary" else "ghost",
					msg = { auth_tab = "key" },
				},
			},
			not show_key and ui.column {
				gap = "small",
				ui.input {
					secret = true,
					value = if state.password == "" then "" else nil,
					placeholder = "Daemon password",
					change = "password",
					submit = "submit-password",
					disabled = busy,
					focus = true,
				},
				ui.row {
					gap = "small",
					ui.button {
						if busy then "Signing in…" else "Sign In",
						variant = "primary",
						disabled = busy or state.password == "",
						msg = "submit-password",
					},
					ui.button {
						"Switch Server",
						variant = "outline",
						to = "chat",
						msg = "choose-login-server",
					},
				},
			},
			show_key and ui.column {
				gap = "small",
				ui.input {
					secret = true,
					value = if state.api_key == "" then "" else nil,
					placeholder = "mk_…",
					change = "api-key",
					submit = "submit-api-key",
					disabled = busy,
					focus = true,
				},
				ui.row {
					gap = "small",
					ui.button {
						"Connect with API Key",
						variant = "primary",
						disabled = busy or state.api_key == "",
						msg = "submit-api-key",
					},
					ui.button {
						"Switch Server",
						variant = "outline",
						to = "chat",
						msg = "choose-login-server",
					},
				},
			},
			(phase.error or phase.reason) and ui.column {
				class = "error-box",
				ui.text { phase.error or phase.reason, size = "small", wrap = true },
			},
		},
	}
end

local function connecting_or_failed_view(m: any, phase: any): any
	local is_failed = phase.kind == "failed"
	local server = m and m.active_server
	return ui.column {
		grow = true,
		align = "center",
		justify = "center",
		padding = "large",
		ui.column {
			class = "center-card",
			width = 460,
			gap = "normal",
			ui.row {
				align = "center",
				gap = "small",
				ui.icon {
					name = if is_failed then "circle-alert" else "loader-circle",
					size = "large",
					spin = not is_failed,
				},
				ui.text {
					if is_failed
						then "Connection Failed"
						elseif phase.kind == "reconnecting" then "Reconnecting to " .. (server and server.name or "Moltis")
						else "Connecting to " .. (server and server.name or "Moltis") .. "…",
					size = "large",
					weight = "semibold",
				},
			},
			phase.reason and ui.text { phase.reason, size = "small", tone = "muted", wrap = true },
			ui.row {
				gap = "small",
				wrap = true,
				ui.button {
					"Retry Now",
					icon = "rotate-cw",
					variant = "primary",
					to = "provider:moltis",
					msg = { retry = true },
				},
				ui.button {
					"Try Demo Mode",
					icon = "sparkles",
					variant = "outline",
					to = "provider:moltis",
					msg = { enter_demo = true },
				},
				ui.button {
					"Servers",
					icon = "server",
					variant = "outline",
					to = "shell",
					msg = { page = "servers" },
				},
			},
		},
	}
end

local function stringify_context(val: any): string
	if type(val) == "string" then
		return val
	end
	if type(val) ~= "table" then
		return tostring(val)
	end
	local lines: { string } = {}
	for k, v in val do
		if type(v) == "string" then
			table.insert(lines, `## {k}\n{v}`)
		elseif type(v) == "table" then
			local count = 0
			for _ in v do
				count += 1
			end
			table.insert(lines, `- **{k}**: ({count} entries)`)
		else
			table.insert(lines, `- **{k}**: {tostring(v)}`)
		end
	end
	table.sort(lines)
	return table.concat(lines, "\n\n")
end

local function guest_action(guest: any, action: string): any
	return { guest = {
		action = action,
		binding = guest.binding,
		revision = guest.revision,
		generation = guest.status and guest.status.generation,
	} }
end

local lifecycle_labels = {
	install = "Install",
	start = "Start",
	stop = "Stop",
	cancelInstall = "Cancel installation",
}

-- Watch owns a separate, single-use editor. Its text never reaches agent-chat.
local function guest_target(m: any): GuestTurn?
	local g = m and m.guest
	local b = g and g.binding
	local status = g and g.status
	if not b or not status or not m.connected or m.demo or not g.open or (g.pending and not g.turn_checking)
		or not g.turn_token or not g.control or status.setupOpen ~= false or status.owner ~= "agent"
		or status.phase ~= "running" or not status.generation or not status.bootID
		or not m.active_server or b.profile ~= m.active_server.id
		or b.server ~= m.generation or b.session ~= m.selected_session then
		return nil
	end
	return {
		token = g.turn_token, binding = b, revision = g.revision,
		generation = status.generation, boot = status.bootID,
		checking = g.turn_checking == true, blocked = g.turn_blocked == true,
	}
end

local function same_turn(a: GuestTurn?, b: GuestTurn?): boolean
	if not a or not b then return false end
	local next_check = (b.checking or b.blocked or a.blocked) and b.revision == a.revision + 1
	return a.token == b.token and (a.revision == b.revision or next_check) and a.generation == b.generation
		and a.boot == b.boot and a.binding.connection == b.binding.connection
		and a.binding.server == b.binding.server and a.binding.profile == b.binding.profile
		and a.binding.session == b.binding.session and a.binding.selection == b.binding.selection
		and a.binding.epoch == b.binding.epoch
end

local function turn_editor(state: State, turn: GuestTurn): any
	local text = state.guest_draft
	local locked = turn.checking or turn.blocked or state.consumed_turn == turn.token
	if text == nil then
		if locked then return nil end
		return ui.button {
			"Use guest for this turn", variant = "outline", small = true, to = "chat",
			msg = { open_guest_turn = turn.token, editor = state.guest_editor },
		}
	end
	return ui.column {
		gap = "small",
		ui.text {
			"Sending this turn lets the model receive screenshots of the virtual Mac and use its keyboard and pointer. Check the screen for sensitive information first.",
			size = "small", wrap = true,
		},
		ui.input {
			placeholder = "What should Moltis do in this virtual Mac?",
			value = if text == "" then "" else nil,
			disabled = locked,
			change = { edit_guest_turn = turn.token, editor = state.guest_editor },
		},
		ui.row {
			gap = "small", wrap = true,
			not locked and ui.button {
				"Send guest turn", variant = "primary", small = true,
				disabled = not string.find(text, "%S"), to = "chat",
				msg = { send_guest_turn = turn.token, editor = state.guest_editor },
			},
			not turn.checking and ui.button {
				"Cancel", variant = "ghost", small = true, to = "chat",
				msg = { cancel_guest_turn = turn.token, editor = state.guest_editor },
			},
		},
	}
end

local function guest_panel(state: State, guest: any): any
	local status = guest.status
	local running = status and status.phase == "running"
	local human = running and status.owner == "human"
	local private = running and status.setupOpen
	local control = guest.control and running and not private and not guest.pending
	local lifecycle = guest.lifecycle
	local action = lifecycle and lifecycle.action
	local button = action and lifecycle_labels[action]
	local label = "Watch unavailable"
	if guest.pending then
		label = "Checking this session’s virtual Mac…"
	elseif private then
		label = "Setup is private. Close the console to resume Watch."
	elseif running then
		label = if not guest.control then "Virtual Mac is running" elseif human then "You have control" else "Moltis has control"
	elseif status and status.phase == "stopped" then
		label = if status.installed then "Virtual Mac is stopped" else "No virtual Mac installed for this session"
	elseif status and status.phase == "installing" then
		label = if guest.cancelling then "Cancelling installation…" else "Installing macOS…"
		if type(status.installationProgress) == "number" then
			label ..= string.format(" %d%%", math.floor(math.clamp(status.installationProgress, 0, 1) * 100))
		end
	elseif status and status.phase == "starting" then
		label = "Starting virtual Mac…"
	elseif status and status.phase == "stopping" then
		label = "Stopping virtual Mac…"
	elseif status and status.phase == "waitingForMacSlot" then
		label = "Waiting for a virtual Mac slot"
	elseif status and status.phase == "failed" then
		label = if status.installed then "Virtual Mac stopped unexpectedly" else "Installation did not finish"
	end

	return ui.column {
		class = "chat-hdr",
		gap = "small",
		shrink = false,
		ui.row {
			align = "center",
			gap = "small",
			wrap = true,
			ui.text { label, weight = "semibold", wrap = true },
			ui.spacer(),
			control and status.owner == "agent" and ui.button {
				"Take control", small = true, variant = "primary",
				to = "provider:moltis", msg = guest_action(guest, "take"),
			},
			control and human and guest.local_setup and status.installerAttached and ui.button {
				"Open setup console", small = true, variant = "outline",
				tooltip = "Open the virtual Mac’s display on this Mac for private setup",
				to = "provider:moltis", msg = guest_action(guest, "setup"),
			},
			control and human and ui.button {
				"Return control", small = true, variant = "primary",
				to = "provider:moltis", msg = guest_action(guest, "return"),
			},
			button and not guest.pending and not guest.cancelling and not private and ui.button {
				button, small = true,
				variant = if action == "install" or action == "start" then "primary" else "outline",
				to = "provider:moltis", msg = guest_action(guest, action),
			},
			guest.turn_blocked and not guest.pending and ui.button {
				"Check permissions", small = true, variant = "outline",
				to = "provider:moltis", msg = guest_action(guest, "checkPermissions"),
			},
			not guest.pending and not guest.turn_blocked and ui.button {
				"Refresh", small = true, variant = "ghost",
				to = "provider:moltis", msg = guest_action(guest, "watch"),
			},
			ui.button {
				"Close Watch", small = true, variant = "ghost",
				to = "provider:moltis", msg = guest_action(guest, "close"),
			},
		},
		not guest.pending and lifecycle and lifecycle.hint and ui.text { lifecycle.hint, size = "small", wrap = true },
		guest.error and ui.text { guest.error, size = "small", wrap = true },
		running and not private and guest.frame and ui.image {
			src = guest.frame, height = if state.guest_draft ~= nil then 140 else 260, fit = "contain",
		},
		guest.turn_sent and ui.text {
			if guest.pending then "Guest turn sent. Refreshing Watch…" else "Guest turn sent. Refresh Watch to authorize another turn.",
			size = "small", wrap = true,
		},
		state.guest_turn and turn_editor(state, state.guest_turn),
	}
end

local function session_header(state: State, m: any): any
	local info = m.selected_session_info
	local session_key = m.selected_session or "main"
	local title = (info and info.title) or session_key
	local current_agent = (info and info.agent_id) or "main"

	local agent_options: { any } = {}
	local current_agent_name = current_agent
	for _, ag in state.agents do
		local label = if ag.emoji and ag.emoji ~= "" then `{ag.emoji} {ag.name or ag.id}` else (ag.name or ag.id)
		table.insert(agent_options, { id = ag.id, label = label })
		if ag.id == current_agent then
			current_agent_name = label
		end
	end

	return ui.column {
		class = "chat-hdr",
		shrink = false,
		gap = "small",
		ui.row {
			align = "center",
			gap = "small",
			state.renaming and ui.row {
				grow = true,
				gap = "small",
				align = "center",
				ui.input {
					id = "rename-session",
					value = state.rename_draft,
					placeholder = "Session title…",
					change = "rename-draft",
					submit = { save_rename = session_key },
					keys = { escape = "cancel-rename" },
					focus = true,
					grow = true,
				},
				ui.button { "Save", small = true, variant = "primary", msg = { save_rename = session_key } },
				ui.button { "Cancel", small = true, variant = "ghost", msg = "cancel-rename" },
			} or ui.row {
				grow = true,
				gap = "small",
				align = "center",
				ui.text { title, weight = "semibold", truncate = true },
				ui.button {
					icon = "pencil",
					small = true,
					variant = "ghost",
					tooltip = "Rename session",
					msg = { start_rename = title },
				},
			},
			#agent_options > 0 and dropdown {
				icon = "bot",
				value = current_agent_name,
				selected = current_agent,
				options = agent_options,
				open = state.agent_menu_open,
				toggle = "toggle-agent-menu",
				dismiss = "close-agent-menu",
				event = "set_session_agent",
				width = 220,
			},
			m.guest and not m.guest.open and ui.button {
				"Watch", icon = "monitor", small = true, variant = "outline",
				tooltip = "Watch this session’s virtual Mac",
				to = "provider:moltis", msg = guest_action(m.guest, "watch"),
			},
			ui.button {
				icon = "git-branch",
				small = true,
				variant = "ghost",
				tooltip = "Fork / branch this session",
				msg = { fork_session = session_key },
			},
			ui.button {
				icon = "minimize-2",
				small = true,
				variant = "ghost",
				tooltip = "Compact session context",
				msg = { compact_session = session_key },
			},
			ui.button {
				icon = "share-2",
				small = true,
				variant = "ghost",
				tooltip = "Create share link",
				msg = { share_session = session_key },
			},
			ui.button {
				icon = "code",
				small = true,
				variant = if state.inspector_open then "outline" else "ghost",
				tooltip = "Inspect raw prompt & full context",
				msg = { toggle_inspector = session_key },
			},
			not state.confirm_delete and ui.button {
				icon = "trash-2",
				small = true,
				variant = "ghost",
				tooltip = "Delete session",
				msg = "ask-delete",
			},
			state.confirm_delete and ui.row {
				gap = "small",
				align = "center",
				ui.button {
					"Confirm Delete",
					small = true,
					variant = "danger",
					msg = { confirm_delete_session = session_key },
				},
				ui.button { "Cancel", small = true, variant = "ghost", msg = "cancel-delete" },
			},
		},
		state.share_url and ui.row {
			class = "notice-ok",
			align = "center",
			gap = "small",
			ui.icon { name = "link", size = "small" },
			ui.text { "Shared link: " .. state.share_url, size = "small", truncate = true },
			ui.spacer(),
			ui.button { "Open", small = true, variant = "outline", to = "app:open", msg = state.share_url },
			ui.button { icon = "x", small = true, variant = "ghost", msg = "dismiss-banners" },
		},
		state.notice and ui.row {
			class = "notice-ok",
			align = "center",
			gap = "small",
			ui.text { state.notice, size = "small" },
			ui.spacer(),
			ui.button { icon = "x", small = true, variant = "ghost", msg = "dismiss-banners" },
		},
		state.error and ui.row {
			class = "error-box",
			align = "center",
			gap = "small",
			ui.text { state.error, size = "small", wrap = true },
			ui.spacer(),
			ui.button { icon = "x", small = true, variant = "ghost", msg = "dismiss-banners" },
		},
	}
end

local function inspector_drawer(state: State, session_key: string): any
	local body_text = if state.inspector_tab == "prompt"
		then (state.raw_prompt or "No raw prompt returned yet.")
		else (state.full_context or "No context data returned yet.")
	return ui.column {
		class = "chat-inspector",
		width = 440,
		shrink = false,
		gap = "small",
		ui.row {
			align = "center",
			gap = "small",
			ui.text { "Session Inspector", weight = "semibold" },
			ui.spacer(),
			ui.button {
				icon = "rotate-cw",
				small = true,
				variant = "ghost",
				tooltip = "Refresh",
				msg = { refresh_inspector = session_key },
			},
			ui.button { icon = "x", small = true, variant = "ghost", msg = "close-inspector" },
		},
		ui.row {
			gap = "small",
			ui.button {
				"Raw Prompt",
				small = true,
				variant = if state.inspector_tab == "prompt" then "primary" else "outline",
				msg = { inspector_tab = "prompt" },
			},
			ui.button {
				"Full Context",
				small = true,
				variant = if state.inspector_tab == "context" then "primary" else "outline",
				msg = { inspector_tab = "context" },
			},
		},
		state.inspector_loading and ui.row {
			gap = "small",
			align = "center",
			ui.icon { name = "loader-circle", size = "small", spin = true },
			ui.text { "Loading from daemon…", size = "small", tone = "muted" },
		},
		ui.column {
			class = "code-box",
			grow = true,
			scroll = true,
			ui.text { body_text, size = "small", wrap = true },
		},
	}
end

local function initial_state(): State
	return {
		guest_editor = 0,
		password = "",
		api_key = "",
		auth_tab = "password",
		renaming = false,
		rename_draft = "",
		confirm_delete = false,
		agent_menu_open = false,
		agents = {},
		agents_loaded = false,
		inspector_open = false,
		inspector_tab = "prompt",
		inspector_loading = false,
		raw_prompt = nil,
		full_context = nil,
		share_url = nil,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Chat",
	subscribe = { "provider/moltis" },

	styles = {
		[".chat-hdr"] = {
			background = "chrome",
			border = "bottom",
			border_color = "border",
			padding = { 8, 16 },
		},
		[".chat-inspector"] = {
			background = "sidebar",
			border = "left",
			border_color = "border",
			padding = { 12, 14 },
		},
	},

	init = initial_state,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.topic == "provider/moltis" then
			local server_id = msg.value and msg.value.active_server and msg.value.active_server.id
			if msg.value and (state.generation ~= msg.value.generation or state.server_id ~= server_id) then
				local next_editor = state.guest_editor + 1
				state = initial_state()
				state.guest_editor = next_editor
				state.generation = msg.value.generation
				state.server_id = server_id
				if not msg.value.connected then return state end
			end
			local m = msg.value
			local target = guest_target(m)
			local same = same_turn(state.guest_turn, target)
			if target and target.token == state.consumed_turn then
				if same and target.blocked then
					state.consumed_turn = nil
				elseif not same then
					target = nil
				end
			end
			if (state.guest_turn or target) and not same then
				state.guest_draft = nil
				state.guest_editor += 1
			end
			state.guest_turn = target
			if not m or not m.phase or m.phase.kind ~= "needs_login" then
				state.password = ""
				state.api_key = ""
			end
			if state.web_url ~= (m and m.web_url) or state.session_key ~= (m and m.selected_session) then
				state.share_url = nil
			end
			state.web_url = m and m.web_url
			state.session_key = m and m.selected_session
			if m and m.connected and not state.agents_loaded then
				state.agents_loaded = true
				return state, { { to = "provider:moltis", msg = { rpc = "agents.list", params = {}, id = "chat-agents" } } }
			elseif m and not m.connected then
				state.agents_loaded = false
			end
		elseif type(msg) == "table" and msg.editor ~= nil then
			local turn = state.guest_turn
			if not turn or msg.editor ~= state.guest_editor or turn.checking or state.consumed_turn == turn.token then return state end
			if turn.blocked and msg.cancel_guest_turn ~= turn.token then return state end
			if msg.open_guest_turn == turn.token and state.guest_draft == nil then
				state.guest_editor += 1
				state.guest_draft = ""
			elseif state.guest_draft ~= nil then
				if msg.edit_guest_turn == turn.token and type(msg.value) == "string" then
					state.guest_draft = msg.value
				elseif msg.cancel_guest_turn == turn.token then
					state.guest_editor += 1
					state.guest_draft = nil
				elseif msg.send_guest_turn == turn.token and string.find(state.guest_draft, "%S") then
					local message = state.guest_draft
					state.guest_editor += 1
					-- Keep the draft local during permission checks. Dispatch removes
					-- the native token, even if the acknowledgement is lost.
					state.consumed_turn = turn.token
					return state, { { to = "provider:moltis", msg = { guest = {
						action = "send", revision = turn.revision, generation = turn.generation,
						binding = turn.binding, turn = { token = turn.token, message = message },
					} } } }
				end
			end
		elseif type(msg) == "table" and msg.reply == "chat-agents" then
			if msg.ok and type(msg.data) == "table" then
				local list = if type(msg.data.agents) == "table" then msg.data.agents else msg.data
				state.agents = list
			end
		elseif type(msg) == "table" and msg.msg == "password" then
			state.password = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "api-key" then
			state.api_key = msg.value or ""
		elseif msg == "choose-login-server" then
			state.password = ""
			state.api_key = ""
			return state, { { to = "shell", msg = { page = "servers" } } }
		elseif type(msg) == "table" and msg.auth_tab then
			state.password = ""
			state.api_key = ""
			state.auth_tab = msg.auth_tab
		elseif msg == "submit-password" or (type(msg) == "table" and msg.msg == "submit-password") then
			local pw = state.password
			if pw ~= "" then
				state.password = ""
				return state, { { to = "provider:moltis", msg = { login_password = pw, server_id = state.server_id, generation = state.generation } } }
			end
		elseif msg == "submit-api-key" or (type(msg) == "table" and msg.msg == "submit-api-key") then
			local key = state.api_key
			if key ~= "" then
				state.api_key = ""
				return state, { { to = "provider:moltis", msg = { login_api_key = key, server_id = state.server_id, generation = state.generation } } }
			end
		elseif type(msg) == "table" and msg.start_rename then
			state.renaming = true
			state.rename_draft = msg.start_rename
			state.confirm_delete = false
		elseif type(msg) == "table" and msg.msg == "rename-draft" then
			state.rename_draft = msg.value or ""
		elseif msg == "cancel-rename" then
			state.renaming = false
		elseif type(msg) == "table" and msg.save_rename then
			local label = string.gsub(state.rename_draft, "^%s*(.-)%s*$", "%1")
			state.renaming = false
			if label ~= "" then
				return state, {
					{
						to = "provider:moltis",
						msg = { rpc = "sessions.patch", params = { key = msg.save_rename, label = label }, id = "chat-rename" },
					},
				}
			end
		elseif type(msg) == "table" and msg.reply == "chat-rename" then
			if msg.ok then
				return state, { { to = "provider:moltis", msg = { refresh_sessions = true } } }
			else
				state.error = msg.error or "Failed to rename session"
			end
		elseif msg == "toggle-agent-menu" then
			state.agent_menu_open = not state.agent_menu_open
		elseif msg == "close-agent-menu" then
			state.agent_menu_open = false
		elseif type(msg) == "table" and msg.set_session_agent then
			state.agent_menu_open = false
			return state, {
				{
					to = "provider:moltis",
					msg = {
						rpc = "agents.set_session",
						params = { agent_id = msg.set_session_agent, session_key = state.session_key or "main" },
						id = "chat-set-agent",
					},
				},
			}
		elseif type(msg) == "table" and msg.reply == "chat-set-agent" then
			if msg.ok then
				state.notice = "Updated session agent"
				return state, { { to = "provider:moltis", msg = { refresh_sessions = true } } }
			else
				state.error = msg.error or "Could not switch agent"
			end
		elseif type(msg) == "table" and msg.fork_session then
			state.notice = nil
			state.error = nil
			return state, {
				{
					to = "provider:moltis",
					msg = { rpc = "sessions.fork", params = { key = msg.fork_session }, id = "chat-fork" },
				},
			}
		elseif type(msg) == "table" and msg.reply == "chat-fork" then
			if msg.ok then
				local new_key = type(msg.data) == "table" and (msg.data.key or msg.data.sessionKey)
				state.notice = "Created branched session"
				local sends: { any } = { { to = "provider:moltis", msg = { refresh_sessions = true } } }
				if type(new_key) == "string" and new_key ~= "" then
					table.insert(sends, { to = "provider:moltis", msg = { select_session = new_key } })
				end
				return state, sends
			else
				state.error = msg.error or "Failed to fork session"
			end
		elseif type(msg) == "table" and msg.compact_session then
			state.notice = nil
			state.error = nil
			return state, {
				{
					to = "provider:moltis",
					msg = { rpc = "chat.compact", params = { sessionKey = msg.compact_session }, id = "chat-compact" },
				},
			}
		elseif type(msg) == "table" and msg.reply == "chat-compact" then
			if msg.ok then
				state.notice = "Session compacted"
			else
				state.error = msg.error or "Failed to compact session"
			end
		elseif type(msg) == "table" and msg.share_session then
			state.share_url = nil
			state.error = nil
			return state, {
				{
					to = "provider:moltis",
					msg = {
						rpc = "sessions.share.create",
						params = { key = msg.share_session, visibility = "public" },
						id = { share_session = msg.share_session, web_url = state.web_url },
					},
				},
			}
		elseif type(msg) == "table" and type(msg.reply) == "table" and msg.reply.share_session then
			if msg.reply.share_session ~= state.session_key or msg.reply.web_url ~= state.web_url then
				return state
			end
			if msg.ok and type(msg.data) == "table" then
				local path = msg.data.path
				if state.web_url and type(path) == "string" and string.match(path, "^/share/[%w_-]+$") then
					state.share_url = state.web_url .. path
				else
					state.error = "No share URL is available for this session"
				end
			else
				state.error = msg.error or "Failed to share session"
			end
		elseif type(msg) == "table" and msg.toggle_inspector then
			state.inspector_open = not state.inspector_open
			if state.inspector_open then
				state.inspector_loading = true
				local key = msg.toggle_inspector
				return state, {
					{ to = "provider:moltis", msg = { rpc = "chat.raw_prompt", params = { sessionKey = key }, id = "chat-raw-prompt" } },
					{ to = "provider:moltis", msg = { rpc = "chat.full_context", params = { sessionKey = key }, id = "chat-full-ctx" } },
				}
			end
		elseif type(msg) == "table" and msg.refresh_inspector then
			state.inspector_loading = true
			local key = msg.refresh_inspector
			return state, {
				{ to = "provider:moltis", msg = { rpc = "chat.raw_prompt", params = { sessionKey = key }, id = "chat-raw-prompt" } },
				{ to = "provider:moltis", msg = { rpc = "chat.full_context", params = { sessionKey = key }, id = "chat-full-ctx" } },
			}
		elseif msg == "close-inspector" then
			state.inspector_open = false
		elseif type(msg) == "table" and msg.inspector_tab then
			state.inspector_tab = msg.inspector_tab
		elseif type(msg) == "table" and msg.reply == "chat-raw-prompt" then
			state.inspector_loading = false
			if msg.ok then
				local data = msg.data
				state.raw_prompt = if type(data) == "table" and type(data.prompt) == "string"
					then data.prompt
					else stringify_context(data)
			else
				state.raw_prompt = "Error: " .. (msg.error or "unavailable")
			end
		elseif type(msg) == "table" and msg.reply == "chat-full-ctx" then
			state.inspector_loading = false
			if msg.ok then
				state.full_context = stringify_context(msg.data)
			else
				state.full_context = "Error: " .. (msg.error or "unavailable")
			end
		elseif msg == "ask-delete" then
			state.confirm_delete = true
		elseif msg == "cancel-delete" then
			state.confirm_delete = false
		elseif type(msg) == "table" and msg.confirm_delete_session then
			state.confirm_delete = false
			return state, { { to = "provider:moltis", msg = { delete_session = msg.confirm_delete_session } } }
		elseif msg == "dismiss-banners" then
			state.share_url = nil
			state.notice = nil
			state.error = nil
		elseif type(msg) == "table" and msg.msg == "open-link" then
			local url = msg.url
			if type(url) == "string" and string.match(url, "^https?://[^/%s]+") and not string.find(url, "[%c%s]") then
				return state, { { to = "app:open", msg = url } }
			end
			state.error = "Chat links must use HTTP or HTTPS"
		end
	end,

	view = function(state: State, app: any)
		local m = app.moltis
		if m == nil then
			return ui.column {
				grow = true,
				align = "center",
				justify = "center",
				ui.icon { name = "loader-circle", size = "large", spin = true },
			}
		end

		local phase = m.phase or { kind = "connecting" }
		if phase.kind == "onboarding" or phase.kind == "local_not_running" then
			return onboarding_view(m, phase, app.window ~= nil and app.window.platform == "macos")
		elseif phase.kind == "untrusted_cert" then
			return untrusted_cert_view(m, phase)
		elseif phase.kind == "needs_login" then
			return needs_login_view(state, m, phase)
		elseif not m.connected and (phase.kind == "failed" or phase.kind == "connecting" or phase.kind == "reconnecting") then
			local rows = m.active_chat and m.active_chat.view and m.active_chat.view.rows or {}
			if #rows == 0 then
				return connecting_or_failed_view(m, phase)
			end
		end

		local agent_name = (m.identity and m.identity.name) or "Moltis"
		local needs_model = m.connected and m.active_server and m.active_server.is_local
			and type(m.models) == "table" and #m.models == 0
		local outdated = m.outdated
		local session_key = m.selected_session or "main"

		return ui.column {
			grow = true,
			gap = "none",
			m.allows_local and not m.demo and m.active_server and m.active_server.is_local and (outdated or m.reinstall) and ui.row {
				class = "outdated-banner",
				align = "center",
				gap = "small",
				ui.icon { name = "circle-arrow-up", size = "small" },
				ui.text {
					if m.reinstall then "Reinstall the local service to use this app’s bundled daemon." else `Local daemon ({outdated.running}) is older than this app's bundled Moltis ({outdated.bundled}).`,
					size = "small",
				},
				ui.spacer(),
				ui.button {
					if m.reinstall then "Reinstall Service" else "Restart Daemon",
					small = true,
					variant = "outline",
					to = "provider:moltis",
					msg = service_action(m, if m.reinstall then "install" else "restart"),
				},
			},
			needs_model and ui.row {
				class = "outdated-banner",
				align = "center",
				wrap = true,
				gap = "small",
				ui.text { "Choose a local model or connect a provider to start chatting.", wrap = true },
				ui.spacer(),
				ui.button {
					"Set up a model",
					variant = "primary",
					to = "shell",
					msg = { page = "providers" },
				},
			},
			session_header(state, m),
			m.guest and m.guest.open and guest_panel(state, m.guest),
			ui.row {
				grow = true,
				gap = "none",
				agent_chat {
					id = m.chat_instance_id,
					chat = session_key,
					title = "Ask " .. agent_name,
					placeholder = "Message " .. agent_name .. " — / for commands",
					suggestions = {
						"What can you help me with?",
						"Check my connected channels & status",
						"Summarize recent activity",
					},
					view = m.active_chat,
					to = "provider:moltis",
					link = "open-link",
				},
				state.inspector_open and inspector_drawer(state, session_key),
			},
		}
	end,
}
