-- Main Chat workspace: renders the active Moltis session with Moonframe's
-- `agent-chat` component (ACP-style folded tool groups, thinking disclosures,
-- streaming markdown, exec approval cards, model picker, context usage), a
-- rich session header (rename, branch/fork, compact, clear,
-- share, raw prompt/context inspector, delete), and native Onboarding /
-- Local Daemon / TLS TOFU / Sign-in flows.

local agent_chat = use "agent-chat"
local knowledge_draft = use "knowledge-draft"
local menu = use "menu"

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
	draft: any?,
	saving: boolean?,
	note_error: string?,
	saved_path: string?,
	epoch: number?,
	guest_turn: GuestTurn?,
	guest_draft: string?,
	guest_editor: number,
	consumed_turn: string?,
	generation: number?,
	server_id: string?,
	password: string,
	api_key: string,
	auth_tab: string,
	use_existing: boolean,
	-- Session header controls
	options: boolean?,
	project_labels: { [string]: any }?,
	renaming: boolean,
	rename_draft: string,
	confirm_delete: boolean,
	agents: { any },
	agents_loaded: boolean,
	default_agent: string,
	-- Context / raw prompt inspector drawer
	inspector_open: boolean,
	inspector_tab: string,
	inspector_loading: boolean,
	raw_prompt: string?,
	full_context: string?,
	-- ACP coding agents: the installed ones offered in the model picker and
	-- the one this session is bound to, if any.
	acp_agents: { any },
	acp_loaded: boolean,
	acp_unsupported: boolean,
	acp_revision: number?,
	acp_session: string?,
	bound_kind: string?,
	-- Latest backend the user picked for this session (nil = a normal model),
	-- applied one request at a time so the last choice wins on slow gateways.
	acp_want: string?,
	acp_want_set: boolean?,
	acp_inflight: boolean?,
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

local function welcome(title: string, detail: string, starting: boolean, actions: any, problem: string?): any
	return ui.column {
		grow = true, align = "center", justify = "center", gap = "none", style = { background = "setup-bg" },
		ui.image { src = "../onboarding/art/identity.png", width = 608, height = 144, fit = "contain" },
		ui.column { width = 480, align = "center", style = { gap = 14, padding = { 6, 0, 34, 0 } },
			ui.text { title, weight = "semibold", style = { font_size = 30, color = "setup-ink" } },
			ui.text { detail, wrap = true, style = { font_size = 15, color = "setup-muted" } },
			if starting then ui.icon { name = "loader-circle", spin = true, size = "large", style = { color = "setup-accent" } } else actions,
			problem and ui.text { problem, wrap = true, style = { color = "setup-error" } },
		},
	}
end

local function welcome_action(label: string, to: string, msg: any, primary: boolean?): any
	return ui.row {
		class = "setup-action", height = 42, align = "center", justify = "center",
		accessibility_label = label, to = to, msg = msg,
		style = { padding = { 0, 18 }, radius = 11, gap = 9, background = if primary then "setup-fill" else "setup-panel" },
		ui.text { label, weight = "semibold", style = { font_size = 15, color = if primary then "#23150d" else "setup-ink" } },
		primary and ui.icon { name = "arrow-right", style = { color = "#23150d" } },
	}
end

local function onboarding_view(m: any, phase: any, is_mac: boolean): any
	local allows_local = m.allows_local == true and not m.demo
		and ((not m.active_server and phase.kind == "onboarding") or (m.active_server and m.active_server.is_local))
	local starting = phase.starting == true
	local unavailable = phase.can_install == false
	local recovering = phase.error ~= nil or unavailable
	local title = "Welcome to Moltis"
	local detail = "Moltis runs in the background when you close the app. For remote access, you can pair with Sheprd Relay or use Tailscale."
	if not allows_local then
		title = "Connect to a Moltis Server"
		detail = "Connect to a server over HTTPS, your local network, or an SSH tunnel."
	elseif starting then
		title = "Starting Moltis…"
		detail = "This may take a moment on first launch."
	elseif recovering then
		title = "Couldn’t connect to Moltis"
		detail = if unavailable
			then "Install the All-in-One app or connect to a remote server."
			else "Retry checks for a running service first. If it’s still offline, you can start it again."
	end

	if allows_local and not recovering then
		return welcome(title, detail, starting, ui.column { align = "center", style = { gap = 14 },
			welcome_action(if is_mac then "Use this Mac" else "Use this computer", "provider:moltis",
				service_action(m, if phase.kind == "onboarding" then "install" else "start"), true),
			ui.row { gap = "small", wrap = true,
				welcome_action("Connect to Remote Server", "shell", { page = "servers" }),
				welcome_action("Try Demo Mode", "provider:moltis", { enter_demo = true }),
			},
		}, nil)
	end
	return ui.column {
		grow = true, align = "center", justify = "center", padding = "large",
		ui.column { class = "center-card", width = 480, gap = "normal",
			ui.text { title, size = "large", weight = "semibold" },
			ui.text { detail, tone = "muted", wrap = true },
			phase.error and ui.column { class = "error-box", ui.text { phase.error, size = "small", wrap = true } },
			not starting and ui.row { gap = "small", wrap = true,
				allows_local and ui.button { "Retry", icon = "rotate-cw", variant = "primary", to = "provider:moltis",
					msg = { retry = true, expected_generation = m.generation } },
				ui.button { if allows_local then "Connect to Remote Server" else "Add Remote Server",
					icon = "globe", variant = if allows_local then "outline" else "primary", to = "shell", msg = { page = "servers" } },
				ui.button { "Try Demo Mode", icon = "sparkles", variant = "ghost", to = "provider:moltis", msg = { enter_demo = true } },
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
	local existing = server and server.is_local and phase.status and phase.status.setup_complete
	if m.can_start_desktop and not state.use_existing then
		local resume = false
		for _, saved in m.servers or {} do
			if saved.id == "desktop-local" then resume = true end
		end
		local detail = if resume then "Continue with your desktop assistant or sign in to the other Moltis installation on this Mac."
			else "Start fresh on this Mac. The app keeps your new assistant’s chats and settings separate from your existing installation."
		return welcome("Welcome to Moltis", detail, false, ui.column { align = "center", style = { gap = 14 },
			welcome_action(if resume then "Open desktop assistant" else "Set up a new assistant", "provider:moltis",
				{ select_server = "desktop-local", server_id = server.id, generation = m.generation }, true),
			ui.row { gap = "small", wrap = true,
				welcome_action("Use existing Moltis", "chat", "use-existing"),
				welcome_action("Connect to Remote Server", "chat", "choose-login-server"),
			},
		}, phase.error)
	end
	if phase.status and phase.status.setup_required then
		return ui.column {
			grow = true, align = "center", justify = "center",
			ui.column {
				class = "center-card", width = 460, gap = "normal",
				ui.text { "Finish server setup", size = "title", weight = "semibold" },
				ui.text { "This server requires secure setup before it accepts connections. Complete setup on the host, then reconnect.", wrap = true },
				ui.row {
					gap = "small",
					state.use_existing and ui.button { "Back", variant = "ghost", to = "chat", msg = "back-to-welcome" },
					server and server.is_local and m.web_url and ui.button { "Open secure setup", variant = "outline", to = "app:open", msg = m.web_url },
					ui.button { "Reconnect", variant = "primary", to = "provider:moltis", msg = { retry = true, expected_generation = m.generation } },
					ui.button { "Switch Server", variant = "outline", to = "chat", msg = "choose-login-server" },
				},
			},
		}
	end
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
				ui.text { if existing then "Welcome back to Moltis" else "Sign in to " .. (server and server.name or "Moltis"), size = "large", weight = "semibold" },
			},
			ui.text {
				if existing and can_password then "Moltis is already set up on this computer. Sign in with your Moltis password or API key to use your existing chats and settings."
				elseif not can_password then "Enter an API key from your Moltis security settings."
				else "Sign in once. Moltis stores an API key in your system keychain.",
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
					placeholder = "Moltis password",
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
			state.use_existing and ui.button { "Back", variant = "ghost", disabled = busy, to = "chat", msg = "back-to-welcome" },
			(phase.error or (not phase.status and phase.reason)) and ui.column {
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
		label = "The console is private. Close it to resume Watch."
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
			control and human and guest.local_setup and status.privateConsole and not status.installerAttached and status.setupOpen == false and ui.button {
				"Open private console", small = true, variant = "outline",
				tooltip = "Use the guest keyboard and pointer while Watch is hidden",
				to = "provider:moltis", msg = guest_action(guest, "console"),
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
		running and not private and guest.video and ui.video {
			source = guest.video, height = if state.guest_draft ~= nil then 140 else 260,
		},
		running and not private and not guest.video and guest.frame and ui.image {
			src = guest.frame, height = if state.guest_draft ~= nil then 140 else 260, fit = "contain",
		},
		guest.turn_sent and ui.text {
			if guest.pending then "Guest turn sent. Refreshing Watch…" else "Guest turn sent. Refresh Watch to authorize another turn.",
			size = "small", wrap = true,
		},
		state.guest_turn and turn_editor(state, state.guest_turn),
	}
end

local ACP_PREFIX = "acp-agent:"

local function acp_rpc(method: string, params: any, id: any): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function acp_name(state: State, kind: string?): string?
	for _, agent in state.acp_agents do
		if agent.kind == kind then return agent.name or agent.kind end
	end
	return kind
end

-- Sends the next bind/unbind needed to reach the backend the user picked
-- last, one request at a time; replies call it again until it settles.
local function acp_next(state: State): { any }
	local key = state.acp_session
	if not key or state.acp_inflight or not state.acp_want_set then return {} end
	if state.acp_want == state.bound_kind then
		state.acp_want_set = false
		return {}
	end
	state.acp_inflight = true
	if state.acp_want then
		return { acp_rpc("external_agents.bind", { sessionKey = key, kind = state.acp_want },
			{ acp = "bind", session = key, kind = state.acp_want }) }
	end
	return { acp_rpc("external_agents.unbind", { sessionKey = key }, { acp = "unbind", session = key }) }
end

-- Effects that keep the ACP list and this session's binding current.
local function acp_sync(state: State, m: any): { any }
	if state.acp_unsupported or not m or not m.connected then return {} end
	local effects: { any } = {}
	local changed = m.external_agents_changed and m.external_agents_changed.revision
	if not state.acp_loaded or changed ~= state.acp_revision then
		state.acp_loaded = true
		state.acp_revision = changed
		table.insert(effects, acp_rpc("external_agents.list", {}, "chat-acp-list"))
	end
	local key = m.selected_session or "main"
	if key ~= state.acp_session then
		state.acp_session = key
		state.bound_kind = nil
		state.acp_want = nil
		state.acp_want_set = false
		state.acp_inflight = false
		table.insert(effects, acp_rpc("external_agents.status", { sessionKey = key }, { acp = "status", session = key }))
	end
	return effects
end

-- The model picker also offers installed ACP agents; choosing one binds the
-- session to it (the provider routes `acp-agent:` choices here).
local function chat_with_acp(chat: any, state: State): any
	if not chat or not chat.view or (#state.acp_agents == 0 and not state.bound_kind) then return chat end
	local session = state.acp_session or ""
	if string.sub(session, 1, 5) == "cron:" then return chat end
	local base = chat.view.model
	local picker = if base then table.clone(base) else { id = "model", name = "Model", send = "setting", kind = "select", choices = {} }
	local choices = table.clone(picker.choices or {})
	for _, agent in state.acp_agents do
		table.insert(choices, { id = ACP_PREFIX .. agent.kind, name = agent.name or agent.kind,
			description = agent.membership or "Coding agent on your gateway", group = "ACP agents" })
	end
	picker.choices = choices
	local projected = table.clone(chat)
	projected.view = table.clone(chat.view)
	if state.bound_kind then
		picker.current = ACP_PREFIX .. state.bound_kind
		picker.current_name = acp_name(state, state.bound_kind)
		projected.view.effort = nil
	elseif not base then
		picker.current = ""
		picker.current_name = "Choose a model"
	end
	projected.view.model = picker
	return projected
end

-- Whether the latest error in the transcript reads like the agent needs to
-- sign in, so the sign-in card shows even when the catalog still says yes.
local function auth_error(chat: any): boolean
	local rows = chat and chat.view and chat.view.rows or {}
	for index = #rows, math.max(1, #rows - 3), -1 do
		local row = rows[index]
		if row.type == "notice" and row.level == "error" and type(row.text) == "string" then
			local text = string.lower(row.text)
			for _, needle in { "auth", "sign in", "signed in", "log in", "login", "logged in", "credential", "api key", "unauthorized", "401" } do
				if string.find(text, needle, 1, true) then return true end
			end
			return false
		end
	end
	return false
end

-- Only the two outer records change. Keep transcript rows shared as they stream.
local function chat_with_agents(chat: any, agents: { any }, current: string): (any, string?)
	if not chat or not chat.view then return chat, nil end
	local selected_name = nil
	local choices = {}
	for _, agent in agents do
		local name = agent.name or agent.id
		if agent.id == current then selected_name = name end
		table.insert(choices, { id = agent.id, name = name, current = agent.id == current })
	end
	if #choices < 2 then return chat, selected_name end
	local projected = table.clone(chat)
	projected.view = table.clone(chat.view)
	projected.view.agents = choices
	return projected, selected_name
end

local function session_header(state: State, m: any, app: any, empty: boolean): any
	local info = m.selected_session_info
	local session_key = m.selected_session or "main"
	local title = if empty then "Moltis" else (info and info.title) or session_key
	local project = info and state.project_labels and state.project_labels[info.project_id]
	local options = ui.button { icon = "ellipsis", variant = "ghost", tooltip = "Session options", msg = "options" }
	if state.options then
		options = ui.popover { open = true, dismiss = "dismiss-options", side = "bottom", align = "end", width = 224,
			content = menu { items = {
				{ id = "rename", label = "Rename", icon = "pencil", msg = { start_rename = title } },
				{ id = "fork", label = "Fork chat", icon = "git-branch", msg = { fork_session = session_key } },
				{ id = "compact", label = "Compact context", icon = "minimize-2", msg = { compact_session = session_key } },
				{ id = "inspect", label = "Inspect prompt", icon = "code", msg = { toggle_inspector = session_key } },
				"separator",
				{ id = "delete", label = "Delete chat", icon = "trash-2", danger = true, msg = "ask-delete" },
			} }, options }
	end
	return ui.column {
		class = "chat-hdr",
		shrink = false,
		gap = "small",
		ui.row {
			drag = true, height = 40,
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
				project and ui.icon { name = "folder", style = { color = project.color } },
				project and ui.text { project.label, tone = "muted", truncate = true },
				project and ui.icon { name = "chevron-right", size = "small", style = { color = "sb-dim" } },
				ui.row { align = "center", gap = "small", msg = "options",
					ui.text { title, style = { font_size = 14 }, weight = "semibold", truncate = true },
					ui.icon { name = "chevron-down", size = "small", style = { color = "sb-dim" } } },
			},
			m.demo and ui.button { "Exit Demo", small = true, variant = "ghost", to = "provider:moltis", msg = { exit_demo = true } },
			app.capabilities and app.capabilities.acp and ui.row { width = 26, height = 26, ui.mount "feedback" },
			m.guest and not m.guest.open and ui.button {
				"Watch", icon = "monitor", small = true, variant = "outline",
				tooltip = "Watch this session’s virtual Mac",
				to = "provider:moltis", msg = guest_action(m.guest, "watch"),
			},
			not empty and ui.button { icon = "book-open", variant = "ghost", tooltip = "Save conversation to Knowledge",
				msg = { save_knowledge = true, session = session_key, generation = m.generation, epoch = m.data_epoch } },
			if empty then ui.button { icon = "lock", variant = "ghost", tooltip = "Privacy and security",
				to = "shell", msg = { page = "settings" } }
			else ui.button { icon = "share", variant = "ghost", tooltip = "Create share link",
				msg = { share_session = session_key } },
			not state.confirm_delete and options,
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
		use_existing = false,
		renaming = false,
		rename_draft = "",
		confirm_delete = false,
		agents = {},
		agents_loaded = false,
		default_agent = "main",
		inspector_open = false,
		inspector_tab = "prompt",
		inspector_loading = false,
		raw_prompt = nil,
		full_context = nil,
		acp_agents = {},
		acp_loaded = false,
		acp_unsupported = false,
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
			background = "background",
			padding = { 7, 20 },
		},
		[".starter"] = { radius = 18, color = "sb-dim", background = "background", font_size = 13,
			padding = { 8, 14 }, border = true, border_color = "sb-line" },
		[".starter:hover"] = { background = "sb-hover" },
		[".chat-inspector"] = {
			background = "sidebar",
			border = "left",
			border_color = "border",
			padding = { 12, 14 },
		},
	},

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "options" then
			state.options = not state.options
			return state
		end
		if type(msg) ~= "table" or (not msg.topic and not msg.reply and not msg.project_labels) then
			state.options = false
		end
		if type(msg) == "table" and msg.project_labels and msg.generation == state.generation then
			state.project_labels = msg.project_labels
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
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
			if not m or m.selected_session ~= state.session_key or m.data_epoch ~= state.epoch then
				state.draft, state.saving, state.saved_path, state.note_error = nil, nil, nil, nil
			end
			state.epoch = m and m.data_epoch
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
				state.options, state.confirm_delete, state.renaming = false, false, false
			end
			state.web_url = m and m.web_url
			state.session_key = m and m.selected_session
			local effects = acp_sync(state, m)
			if m and m.connected and not state.agents_loaded then
				state.agents_loaded = true
				table.insert(effects, { to = "provider:moltis", msg = { rpc = "agents.list", params = {}, id = "chat-agents" } })
			elseif m and not m.connected then
				state.agents_loaded = false
				state.acp_loaded = false
				state.acp_session = nil
			end
			if #effects > 0 then return state, effects end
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
		elseif type(msg) == "table" and msg.reply == "chat-acp-list" then
			if msg.ok and type(msg.data) == "table" then
				local list = if type(msg.data.agents) == "table" then msg.data.agents else msg.data
				state.acp_agents = {}
				for _, agent in list do
					if type(agent) == "table" and agent.installed and agent.isAcp and type(agent.kind) == "string" then
						table.insert(state.acp_agents, agent)
					end
				end
			elseif type(msg.error) == "string" and string.find(string.lower(msg.error), "unknown method", 1, true) then
				state.acp_unsupported = true
			end
		elseif type(msg) == "table" and type(msg.reply) == "table" and msg.reply.acp then
			local reply = msg.reply
			if reply.session ~= state.acp_session then return state end
			if reply.acp == "status" then
				state.bound_kind = if msg.ok and type(msg.data) == "table" and msg.data.bound then msg.data.kind else nil
			elseif reply.acp == "bind" or reply.acp == "unbind" then
				state.acp_inflight = false
				if msg.ok then
					state.bound_kind = if reply.acp == "bind" then reply.kind else nil
				else
					-- Drop the pending choice so a failing request is not retried forever.
					state.acp_want_set = false
					state.error = msg.error
						or (if reply.acp == "bind" then "Could not switch to that coding agent"
							else "Could not switch back to the model")
				end
				local effects = acp_next(state)
				if msg.ok and #effects == 0 and reply.acp == "bind" and state.bound_kind == reply.kind then
					state.notice = `This chat now uses {acp_name(state, reply.kind)}`
				end
				return state, effects
			end
		elseif type(msg) == "table" and type(msg.acp_select) == "string" then
			local key = state.acp_session
			if not key or string.sub(key, 1, 5) == "cron:" then return state end
			if not state.acp_inflight and msg.acp_select == state.bound_kind then return state end
			state.error = nil
			state.acp_want = msg.acp_select
			state.acp_want_set = true
			return state, acp_next(state)
		elseif type(msg) == "table" and type(msg.model_selected) == "string" then
			local key = state.acp_session
			if not key then return state end
			-- Nothing bound and nothing on the way: a plain model switch.
			if not state.bound_kind and not state.acp_inflight then
				state.acp_want_set = false
				return state
			end
			state.acp_want = nil
			state.acp_want_set = true
			return state, acp_next(state)
		elseif type(msg) == "table" and msg.reply == "chat-agents" then
			if msg.ok and type(msg.data) == "table" then
				local list = if type(msg.data.agents) == "table" then msg.data.agents else msg.data
				state.agents = list
				state.default_agent = msg.data.default_id or "main"
			end
		elseif type(msg) == "table" and msg.msg == "password" then
			state.password = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "api-key" then
			state.api_key = msg.value or ""
		elseif msg == "use-existing" or msg == "back-to-welcome" then
			state.password = ""
			state.api_key = ""
			state.use_existing = msg == "use-existing"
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
		elseif type(msg) == "table" and msg.reply == "chat-set-agent" then
			if msg.ok then
				state.notice = "Updated session agent"
				return state, { { to = "provider:moltis", msg = { refresh_sessions = true } } }
			else
				state.error = msg.error or "Could not switch agent"
			end
		elseif type(msg) == "table" and msg.fork_session then
			if msg.fork_point and (msg.fork_session ~= state.session_key or msg.generation ~= state.generation) then return state end
			state.notice = nil
			state.error = nil
			return state, {
				{
					to = "provider:moltis",
					msg = { rpc = "sessions.fork", params = { key = msg.fork_session, forkPoint = msg.fork_point },
						chat = msg.fork_session, expected_generation = msg.generation, reply_epoch = msg.epoch,
						id = { fork = msg.fork_session } },
				},
			}
		elseif type(msg) == "table" and type(msg.reply) == "table" and msg.reply.fork then
			if msg.reply.fork ~= state.session_key then return state end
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
		elseif type(msg) == "table" and msg.save_knowledge then
			if state.draft or (msg.session and msg.session ~= state.session_key) or (msg.generation and msg.generation ~= state.generation)
				or (msg.epoch and msg.epoch ~= state.epoch) then return state end
			state.saved_path, state.note_error = nil, nil
			return state, { { to = "provider:moltis", msg = { knowledge_draft = msg.save_knowledge,
				expected_generation = state.generation, reply_epoch = state.epoch, chat = state.session_key } } }
		elseif type(msg) == "table" and msg.reply == "knowledge-draft" then
			local d = msg.draft
			if not d then state.note_error = "No completed reply available to save." return state end
			if d.session ~= state.session_key or d.generation ~= state.generation or d.epoch ~= state.epoch then return state end
			state.inspector_open, state.draft = false, d
		elseif msg == "cancel-note" and not state.saving then
			state.draft, state.note_error = nil, nil
		elseif type(msg) == "table" and msg.create_note and state.draft and msg.create_note == state.draft.id and not state.saving then
			state.saving, state.note_error = true, nil
			return state, { { to = "provider:moonbase:app", msg = { id = state.draft.id,
				create = { path = msg.path, text = msg.text, unique = true } } } }
		elseif type(msg) == "table" and state.saving and state.draft and msg.reply == state.draft.id then
			state.saving = false
			if msg.ok and msg.path then state.saved_path, state.draft = msg.path, nil
			else state.note_error = msg.error or "Could not save note." end
		elseif type(msg) == "table" and msg.toggle_inspector then
			if state.draft then return state end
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
		elseif type(msg) == "table" and msg.msg == "action-link" then
			return state, { { to = "provider:moltis", msg = { action_link = { url = msg.url, expires = msg.expires } } } }
		elseif type(msg) == "table" and msg.msg == "expired-link" then
			state.error = "This link expired or is unavailable."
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

		local current_agent = (m.selected_session_info and m.selected_session_info.agent_id) or state.default_agent
		local chat, selected_name = chat_with_agents(m.active_chat, state.agents, current_agent)
		chat = chat_with_acp(chat, state)
		local sign_in_card = m.connected and state.bound_kind and not state.acp_unsupported and ui.mount {
			"coding-agents", id = "chat",
			props = { variant = "sign_in", kind = state.bound_kind, force = auth_error(chat) },
		}
		local agent_name = selected_name or (m.identity and m.identity.name) or "Moltis"
		local needs_model = m.connected and m.active_server and m.active_server.is_local
			and type(m.models) == "table" and #m.models == 0
		local empty = m.connected and chat and chat.view and #(chat.view.rows or {}) == 0
			and not m.guest and not state.inspector_open and (not m.selected_session_info or (m.selected_session_info.message_count or 0) == 0)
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
					"Remote access",
					variant = "outline",
					to = "shell",
					msg = { page = "remote" },
				},
				ui.button {
					"Set up a model",
					variant = "primary",
					to = "shell",
					msg = { page = "providers" },
				},
			},
			session_header(state, m, app, empty),
			state.saved_path and ui.row { align = "center", class = "notice-ok", ui.icon { "check" }, ui.text { "Saved to Knowledge" },
				ui.button { "Open note", small = true, variant = "ghost", to = "shell", msg = { page = "knowledge", path = state.saved_path } } },
			state.note_error and not state.draft and ui.text { state.note_error, tone = "danger" },
			m.guest and m.guest.open and guest_panel(state, m.guest),
			ui.row {
				grow = true,
				gap = "none",
				ui.spacer(),
				ui.column { width = if state.inspector_open or state.draft then nil else 720, grow = state.inspector_open or state.draft ~= nil, gap = "none",
					empty and ui.spacer(),
					empty and ui.column { align = "center", style = { gap = 15 },
						ui.row { align = "center", gap = "none",
							ui.text { "✦", style = { font_size = 15, color = "setup-current-border" } },
							ui.image { src = "../onboarding/art/mascot-v2.png", width = 84, height = 70, fit = "contain" },
							ui.column { ui.text { "✦", style = { font_size = 19, color = "setup-completed-border" } }, ui.row { height = 24 } } },
						ui.text { "What’s on your mind?", weight = "semibold", style = { font_size = 27 } } },
					sign_in_card,
					ui.column { grow = not empty, height = if empty then 151 else nil,
						agent_chat {
							id = m.chat_instance_id, chat = session_key, agent = current_agent,
							title = "Ask " .. agent_name, placeholder = "Message " .. agent_name,
							view = chat, to = "provider:moltis", link = "open-link",
						} },
					empty and ui.row { align = "center", justify = "center", wrap = true,
						ui.button { "Plan my day", icon = "calendar-days", variant = "outline", class = "starter",
							to = "provider:moltis", msg = { chat = session_key, prompt = "Help me plan my day", expected_generation = m.generation } },
						ui.button { "Catch up on messages", icon = "mail", variant = "outline", class = "starter",
							to = "provider:moltis", msg = { chat = session_key, prompt = "Catch me up on my recent messages", expected_generation = m.generation } },
						ui.button { "Explore a project", icon = "folder", variant = "outline", class = "starter",
							to = "shell", msg = { page = "projects" } } },
					empty and ui.spacer() },
				ui.spacer(),
				state.inspector_open and inspector_drawer(state, session_key),
				state.draft and knowledge_draft { id = state.draft.id, draft = state.draft, saving = state.saving == true, error = state.note_error },
			},
		}
	end,
}
