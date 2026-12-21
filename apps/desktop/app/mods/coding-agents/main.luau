-- Coding agents (ACP) on the connected Moltis gateway: install them, sign
-- them in with a membership (browser, device code, pasted code) or an API
-- key, and follow progress live. The gateway runs every CLI; this app only
-- calls `external_agents.catalog/install/auth.*` and listens for
-- `external_agents.changed`.
--
-- Always mounted with an id and props, never on its own:
--   variant = "full"         every agent, memberships first (Agents page)
--   variant = "memberships"  agents with a subscription (AI Providers page)
--   variant = "sign_in"      one agent's sign-in card (`agent` id or `kind`), in chat

local settings_group = use "settings-group"
local status_pill = use "status-pill"
local secret_field = use "secret-field"

type Props = {
	variant: string?,
	agent: string?,
	kind: string?,
	force: boolean?,
	skin: string?,
}

type State = {
	server_id: string?,
	generation: number?,
	epoch: number?,
	loaded: boolean,
	loading: boolean,
	unsupported: boolean,
	agents: { any },
	legacy: { any },
	revision: number,
	latest_revision: number,
	picking: string?,
	code: string,
	busy: { [string]: string },
	started: { [string]: boolean },
	after_install: { [string]: boolean },
	opened: { [string]: string },
	poll_pending: boolean,
	error: string?,
}

local POLL_TIMER = "ca-poll"

local BRANDS: { [string]: string } = {
	codex = "#10A37F",
	claude = "#D97757",
	antigravity = "#4285F4",
	copilot = "#24292F",
	gemini = "#1A73E8",
	kimi = "#16191E",
	muse = "#7C3AED",
	opencode = "#334155",
	pi = "#0EA5E9",
}

local function initial_state(): State
	return {
		loaded = false,
		loading = false,
		unsupported = false,
		agents = {},
		legacy = {},
		revision = 0,
		latest_revision = 0,
		code = "",
		busy = {},
		started = {},
		after_install = {},
		opened = {},
		poll_pending = false,
	}
end

local function rpc(state: State, method: string, params: any, op: string, id: string?): any
	return {
		to = "provider:moltis",
		msg = {
			rpc = method,
			params = params,
			expected_generation = state.generation,
			id = { op = op, agent = id, generation = state.generation, epoch = state.epoch, server_id = state.server_id },
		},
	}
end

local function load(state: State): { any }
	state.loading = true
	state.revision = state.latest_revision
	return { rpc(state, "external_agents.catalog", {}, "catalog") }
end

local function find(state: State, id: string?): any
	for _, agent in state.agents do
		if agent.id == id then return agent end
	end
	return nil
end

local function find_for(state: State, props: Props?): any
	if not props then return nil end
	if props.agent then return find(state, props.agent) end
	for _, agent in state.agents do
		for _, kind in (agent.kinds or {}) do
			if kind == props.kind then return agent end
		end
	end
	return nil
end

local function replace(state: State, agent: any)
	if type(agent) ~= "table" or type(agent.id) ~= "string" then return end
	for index, existing in state.agents do
		if existing.id == agent.id then
			state.agents[index] = agent
			return
		end
	end
	table.insert(state.agents, agent)
end

local function auth_phase(agent: any): string?
	return if type(agent.auth) == "table" then agent.auth.phase else nil
end

local function installing(agent: any): boolean
	return type(agent.install) == "table" and agent.install.state == "running"
end

local function active(agent: any): boolean
	return installing(agent) or auth_phase(agent) == "in_progress"
end

local function unknown_method(err: any): boolean
	return type(err) == "string" and string.find(string.lower(err), "unknown method", 1, true) ~= nil
end

local function trusted_url(url: any): boolean
	return type(url) == "string" and string.match(url, "^https://[%w%.%-]+[/?#]?") ~= nil
end

-- Effects that follow a fresh agent state: open a sign-in page this view
-- started once, continue an install into sign-in, and keep polling while
-- something runs (events also arrive, polling covers gateways and clients
-- that do not receive them).
local function follow_up(state: State, props: Props?): { any }
	local effects: { any } = {}
	local running = false
	for _, agent in state.agents do
		running = running or active(agent)
		local auth = agent.auth
		if state.started[agent.id] and auth_phase(agent) == "in_progress" and trusted_url(auth.url)
			and state.opened[agent.id] ~= auth.url then
			state.opened[agent.id] = auth.url
			table.insert(effects, { to = "app:open", msg = auth.url })
		end
		if state.after_install[agent.id] and agent.installed then
			state.after_install[agent.id] = nil
			local methods = agent.authMethods or {}
			if #methods == 1 then
				state.started[agent.id] = true
				state.busy[agent.id] = "auth"
				table.insert(effects, rpc(state, "external_agents.auth.start", { id = agent.id, methodId = methods[1].id }, "auth", agent.id))
			elseif #methods > 1 and not agent.authenticated then
				state.picking = agent.id
			end
		elseif state.after_install[agent.id] and type(agent.install) == "table" and agent.install.state == "failed" then
			state.after_install[agent.id] = nil
		end
	end
	if running and props and not state.poll_pending then
		state.poll_pending = true
		table.insert(effects, { to = "provider:moltis", msg = { timer = POLL_TIMER, after_ms = 1500 } })
	end
	return effects
end

local function sign_in(state: State, agent: any): { any }
	state.error = nil
	state.code = ""
	if not agent.installed then
		if not agent.installable then return {} end
		state.after_install[agent.id] = true
		state.busy[agent.id] = "install"
		return { rpc(state, "external_agents.install", { id = agent.id }, "install", agent.id) }
	end
	local methods = agent.authMethods or {}
	if #methods == 1 then
		state.started[agent.id] = true
		state.busy[agent.id] = "auth"
		return { rpc(state, "external_agents.auth.start", { id = agent.id, methodId = methods[1].id }, "auth", agent.id) }
	end
	state.picking = if state.picking == agent.id then nil else agent.id
	return {}
end

local function apply_updates(state: State, changed: any)
	if type(changed) ~= "table" or type(changed.revision) ~= "number" then return end
	state.latest_revision = changed.revision
	if not state.loaded then
		state.revision = changed.revision
		return
	end
	for _, entry in (changed.agents or {}) do
		if type(entry) == "table" and type(entry.seq) == "number" and entry.seq > state.revision then
			replace(state, entry.agent)
		end
	end
	state.revision = math.max(state.revision, changed.revision)
end

local function on_reply(state: State, msg: any, props: Props?): { any }
	local target = msg.reply
	if target.generation ~= state.generation or target.epoch ~= state.epoch or target.server_id ~= state.server_id then
		return {}
	end
	local id = target.agent
	if id then state.busy[id] = nil end
	if target.op == "catalog" then
		state.loading = false
		if msg.ok and type(msg.data) == "table" then
			state.loaded = true
			state.unsupported = false
			state.agents = if type(msg.data.agents) == "table" then msg.data.agents else {}
		elseif unknown_method(msg.error) then
			state.loaded = true
			state.unsupported = true
			return { rpc(state, "external_agents.list", {}, "legacy") }
		else
			state.error = msg.error or "Could not load coding agents"
		end
	elseif target.op == "legacy" then
		if msg.ok and type(msg.data) == "table" then
			state.legacy = if type(msg.data.agents) == "table" then msg.data.agents else msg.data
		end
	elseif target.op == "install" then
		local agent = find(state, id)
		if msg.ok and agent then
			agent.install = { state = "running", detail = "Starting install…" }
		elseif not msg.ok then
			if id then state.after_install[id] = nil end
			state.error = if unknown_method(msg.error) then "Update Moltis on your gateway to install agents from here." else (msg.error or "Install failed")
		end
	elseif target.op == "auth" or target.op == "submit" then
		if msg.ok and type(msg.data) == "table" and msg.data.id then
			replace(state, msg.data)
			state.picking = nil
		elseif not msg.ok then
			state.error = if unknown_method(msg.error) then "Update Moltis on your gateway to sign agents in from here." else (msg.error or "Sign-in failed")
		end
	elseif target.op == "cancel" then
		local agent = find(state, id)
		if msg.ok and agent then agent.auth = nil end
		if not msg.ok then state.error = msg.error or "Could not cancel sign-in" end
	end
	return follow_up(state, props)
end

local function open_agents_page(): { any }
	return {
		{ to = "agents", msg = { tab = "coding", sync = true } },
		{ to = "shell", msg = { page = "agents" } },
	}
end

local function handle(state: State, msg: any, props: Props?)
	if type(msg) == "table" and msg.topic == "provider/moltis" then
		local m = msg.value
		local server = m and m.connected and m.active_server and m.active_server.id or nil
		local generation, epoch = m and m.generation, m and m.data_epoch
		if server ~= state.server_id or generation ~= state.generation or epoch ~= state.epoch then
			state = initial_state()
			state.server_id, state.generation, state.epoch = server, generation, epoch
		end
		if not server then return state end
		apply_updates(state, m.external_agents_changed)
		-- Only a mounted instance (with props) talks to the gateway.
		if props and not state.loaded and not state.loading then
			return state, load(state)
		end
		return state, follow_up(state, props)
	end
	if not state.server_id then return state end
	if type(msg) == "table" and msg.timer == POLL_TIMER then
		state.poll_pending = false
		if props and not state.loading then return state, load(state) end
		return state
	end
	if type(msg) == "table" and type(msg.reply) == "table" then
		return state, on_reply(state, msg, props)
	end
	if type(msg) == "table" and msg.msg == "ca-code" then
		state.code = msg.value or ""
		return state
	end
	if type(msg) ~= "table" or not msg.ca then return state end
	local agent = find(state, msg.id)
	if msg.ca == "refresh" then
		state.error = nil
		return state, load(state)
	elseif msg.ca == "open_all" then
		return state, open_agents_page()
	elseif not agent then
		return state
	elseif msg.ca == "install" and not installing(agent) then
		state.error = nil
		state.busy[agent.id] = "install"
		return state, { rpc(state, "external_agents.install", { id = agent.id }, "install", agent.id) }
	elseif msg.ca == "sign_in" then
		return state, sign_in(state, agent)
	elseif msg.ca == "start" and type(msg.method) == "string" then
		state.error = nil
		state.code = ""
		state.started[agent.id] = true
		state.opened[agent.id] = nil
		state.busy[agent.id] = "auth"
		return state, { rpc(state, "external_agents.auth.start", { id = agent.id, methodId = msg.method }, "auth", agent.id) }
	elseif msg.ca == "submit" then
		local typed = if type(msg.value) == "string" and msg.value ~= "" then msg.value else state.code
		local code = string.gsub(typed, "^%s*(.-)%s*$", "%1")
		-- Never keep or echo the secret once it is sent.
		state.code = ""
		if code == "" or state.busy[agent.id] then return state end
		state.error = nil
		state.busy[agent.id] = "submit"
		return state, { rpc(state, "external_agents.auth.submit", { id = agent.id, code = code }, "submit", agent.id) }
	elseif msg.ca == "cancel" then
		state.code = ""
		state.picking = nil
		state.after_install[agent.id] = nil
		state.busy[agent.id] = "cancel"
		return state, { rpc(state, "external_agents.auth.cancel", { id = agent.id }, "cancel", agent.id) }
	elseif msg.ca == "close" then
		state.code = ""
		state.started[agent.id] = nil
		if state.picking == agent.id then state.picking = nil end
		if auth_phase(agent) ~= "in_progress" then agent.auth = nil end
	end
	return state
end

-- View ----------------------------------------------------------------------

local LOGOS: { [string]: string } = {
	codex = "agent-codex",
	claude = "agent-claude",
	gemini = "agent-gemini",
	copilot = "agent-copilot",
	opencode = "agent-opencode",
}

-- Logos keep their brand color where it reads on light and dark surfaces;
-- near-black brands (Copilot, OpenCode) follow the text color.
local LOGO_TINTS: { [string]: string } = {
	codex = "#10A37F",
	claude = "#D97757",
	gemini = "#1A73E8",
}

local function brand_tile(agent: any, size: number): any
	local logo = LOGOS[agent.id]
	if logo then
		return ui.row {
			width = size,
			height = size,
			shrink = false,
			align = "center",
			justify = "center",
			style = { background = "muted", border = true, border_color = "border", radius = math.floor(size / 4) },
			ui.icon { name = logo :: any, style = { font_size = math.floor(size * 0.6), color = LOGO_TINTS[agent.id] or "foreground" } },
		}
	end
	local letter = string.upper(string.sub(agent.name or agent.id or "?", 1, 1))
	return ui.row {
		width = size,
		height = size,
		shrink = false,
		align = "center",
		justify = "center",
		style = { background = BRANDS[agent.id] or "#64748B", radius = math.floor(size / 4) },
		ui.text { letter, weight = "bold", style = { color = "#ffffff", font_size = math.floor(size / 2) } },
	}
end

local function state_pill(state: State, agent: any): any
	if installing(agent) or state.busy[agent.id] == "install" then
		return status_pill { label = "Installing…", tone = "accent", icon = "loader-circle" }
	elseif not agent.installed and type(agent.install) == "table" and agent.install.state == "failed" then
		return status_pill { label = "Install failed", tone = "danger", dot = true }
	elseif not agent.installed then
		return status_pill { label = "Not installed", tone = "neutral" }
	elseif auth_phase(agent) == "in_progress" then
		return status_pill { label = "Signing in…", tone = "accent", dot = true }
	elseif agent.authenticated then
		return status_pill { label = "Signed in", tone = "success", dot = true }
	end
	return status_pill { label = "Needs sign-in", tone = "warning", dot = true }
end

local function method_icon(kind: string?): string
	if kind == "api_key" then return "key-round" end
	if kind == "device_code" then return "smartphone" end
	return "log-in"
end

local function chooser(state: State, agent: any, inline: boolean?): any
	local buttons: { any } = {}
	for _, method in (agent.authMethods or {}) do
		table.insert(buttons, ui.row {
			key = "m-" .. tostring(method.id),
			class = "ca-method",
			align = "center",
			gap = "small",
			msg = { ca = "start", id = agent.id, method = method.id },
			ui.icon { name = method_icon(method.kind) :: any, size = "small" },
			ui.column {
				grow = true,
				gap = "none",
				ui.text { method.name or method.id, weight = "medium" },
				method.description and ui.text { method.description, size = "small", tone = "muted", wrap = true },
			},
			ui.icon { name = "chevron-right", size = "small" },
		})
	end
	return ui.column {
		class = "ca-card",
		gap = "small",
		ui.text { `Choose how {agent.name} signs in on your gateway.`, size = "small", tone = "muted", wrap = true },
		#buttons > 0 and ui.column { gap = "small", table.unpack(buttons) }
			or ui.text { agent.loginHint or "No sign-in method is available from here.", size = "small", wrap = true },
		#buttons > 0 and agent.loginHint and agent.loginHint ~= ""
			and ui.text { agent.loginHint, size = "small", tone = "muted", wrap = true },
		not inline and ui.row { ui.spacer(), ui.button { "Cancel", small = true, variant = "ghost", msg = { ca = "close", id = agent.id } } },
	}
end

local function auth_card(state: State, agent: any): any
	local auth = agent.auth
	local phase = auth_phase(agent)
	local busy = state.busy[agent.id]
	if phase == "failed" then
		return ui.column {
			class = "ca-card",
			gap = "small",
			ui.row { gap = "small", align = "center",
				ui.icon { name = "triangle-alert", size = "small", style = { color = "danger" } },
				ui.text { `Signing in to {agent.name} failed`, weight = "semibold" } },
			ui.text { auth.message or "The sign-in did not finish.", size = "small", wrap = true, style = { color = "danger" } },
			ui.row { gap = "small", ui.spacer(),
				ui.button { "Close", small = true, variant = "ghost", msg = { ca = "close", id = agent.id } },
				ui.button { "Try again", small = true, variant = "primary", msg = { ca = "sign_in", id = agent.id } } },
		}
	elseif phase == "succeeded" then
		return ui.row {
			class = "ca-card",
			align = "center",
			gap = "small",
			ui.icon { name = "circle-check", size = "small", style = { color = "success" } },
			ui.column { grow = true, ui.text { `Signed in to {agent.name}.`, weight = "medium" } },
			ui.button { "Done", small = true, variant = "outline", msg = { ca = "close", id = agent.id } },
		}
	end
	local code = if type(auth.userCode) == "string" and string.match(auth.userCode, "^[%w%-]+$") then auth.userCode else nil
	local url = if trusted_url(auth.url) then auth.url else nil
	return ui.column {
		class = "ca-card",
		gap = "small",
		ui.row { gap = "small", align = "center",
			ui.icon { name = "key-round", size = "small", style = { color = "accent" } },
			ui.column { grow = true, ui.text { `Sign in to {agent.name}`, weight = "semibold" } },
			ui.button { "Cancel", small = true, variant = "ghost", disabled = busy == "cancel", msg = { ca = "cancel", id = agent.id } } },
		auth.instructions and auth.instructions ~= "" and ui.text { auth.instructions, size = "small", tone = "muted", wrap = true },
		code and ui.row { class = "ca-code", align = "center", gap = "normal",
			ui.column { grow = true, ui.text { code, weight = "bold", style = { font_size = 24, font = "mono" } } },
			ui.button { "Copy code", icon = "copy", small = true, variant = "outline", copy = code } },
		url and ui.row { gap = "small", align = "center",
			ui.button { "Open sign-in page", icon = "external-link", small = true, variant = "primary", to = "app:open", msg = url },
			ui.column { grow = true, ui.text { url, size = "small", tone = "muted", truncate = true } } },
		auth.expectsCode and ui.row { gap = "small", align = "center",
			secret_field {
				id = "ca-code-" .. agent.id,
				value = state.code,
				placeholder = auth.codeLabel or "Code",
				change = "ca-code",
				submit = { ca = "submit", id = agent.id },
				disabled = busy == "submit",
			},
			ui.button { if busy == "submit" then "Submitting…" else "Submit", small = true, variant = "primary",
				disabled = busy == "submit" or state.code == "", msg = { ca = "submit", id = agent.id } } },
		not auth.expectsCode and ui.row { gap = "small", align = "center",
			ui.icon { name = "loader-circle", size = "small", spin = true },
			ui.text { if url or code then "Waiting for you to finish in the browser…" else "Waiting for the sign-in link…", size = "small", tone = "muted" } },
	}
end

-- What shows under an agent's row: install progress or failure, the method
-- chooser, the live sign-in card, or how to set it up by hand.
local function details(state: State, agent: any, choosing: boolean?): { any }
	local out: { any } = {}
	if installing(agent) then
		table.insert(out, ui.row { gap = "small", align = "center",
			ui.icon { name = "loader-circle", size = "small", spin = true },
			ui.text { agent.install.detail or `Installing {agent.name} on your gateway…`, size = "small", tone = "muted", wrap = true } })
	elseif not agent.installed and type(agent.install) == "table" and agent.install.state == "failed" then
		table.insert(out, ui.row { gap = "small", align = "start",
			ui.icon { name = "circle-alert", size = "small", style = { color = "danger" } },
			ui.text { agent.install.detail or "The install failed.", size = "small", wrap = true, style = { color = "danger" } } })
	elseif not agent.installed and not agent.installable and agent.loginHint and agent.loginHint ~= "" then
		table.insert(out, ui.text { agent.loginHint, size = "small", tone = "muted", wrap = true })
	end
	local phase = auth_phase(agent)
	if phase == "in_progress" or ((phase == "failed" or phase == "succeeded") and state.started[agent.id]) then
		table.insert(out, auth_card(state, agent))
	elseif state.picking == agent.id or choosing then
		table.insert(out, chooser(state, agent, choosing))
	end
	return out
end

local function actions(state: State, agent: any): { any }
	local busy = state.busy[agent.id]
	if installing(agent) or busy == "install" then return {} end
	if not agent.installed then
		if not agent.installable then return {} end
		local failed = type(agent.install) == "table" and agent.install.state == "failed"
		return { ui.button { if failed then "Retry" else "Install", icon = if failed then "rotate-cw" else "download",
			small = true, variant = if failed then "outline" else "primary", msg = { ca = "install", id = agent.id } } }
	end
	if auth_phase(agent) == "in_progress" or #(agent.authMethods or {}) == 0 then return {} end
	return { ui.button {
		if busy == "auth" then "Starting…" elseif agent.authenticated then "Sign in again" else "Sign in",
		icon = "log-in",
		small = true,
		variant = if agent.authenticated then "ghost" else "primary",
		disabled = busy == "auth",
		msg = { ca = "sign_in", id = agent.id },
	} }
end

local function agent_row(state: State, agent: any, show_membership: boolean): any
	local subtitle: { string } = {}
	if show_membership and agent.membership then table.insert(subtitle, agent.membership) end
	if agent.version then table.insert(subtitle, "v" .. tostring(agent.version)) end
	local failed = type(agent.install) == "table" and agent.install.state == "failed"
	if not agent.installed and agent.installable and not installing(agent) and not failed then table.insert(subtitle, "One-click install") end
	local extra = details(state, agent)
	return ui.column {
		key = "agent-" .. tostring(agent.id),
		class = "ca-row",
		gap = "small",
		ui.row {
			align = "center",
			gap = "normal",
			brand_tile(agent, 30),
			ui.column {
				grow = true,
				gap = "none",
				ui.row { align = "center", gap = "small",
					ui.text { agent.name or agent.id, weight = "medium" },
					state_pill(state, agent) },
				#subtitle > 0 and ui.text { table.concat(subtitle, " · "), size = "small", tone = "muted" },
			},
			ui.row { gap = "small", align = "center", shrink = false, table.unpack(actions(state, agent)) },
		},
		#extra > 0 and ui.column { gap = "small", style = { padding = { 0, 0, 0, 42 } }, table.unpack(extra) },
	}
end

local function feedback(state: State): any
	return state.error and ui.row { class = "error-box", align = "center", gap = "small",
		ui.column { grow = true, ui.text { state.error, size = "small", wrap = true } },
		ui.button { icon = "rotate-cw", small = true, variant = "ghost", tooltip = "Reload", msg = { ca = "refresh" } } }
end

local function unsupported_view(state: State, skin: string): any
	local rows: { any } = {}
	for _, ext in state.legacy do
		local available = ext.installed == true or ext.available == true
		table.insert(rows, ui.row { key = "legacy-" .. tostring(ext.kind or ext.id or ext.name), class = "ca-row", align = "center", gap = "small",
			ui.icon { name = "terminal", size = "small" },
			ui.column { grow = true, ui.text { ext.name or ext.kind or ext.id or "Agent" } },
			status_pill { label = if available then "Installed" else "Not installed", tone = if available then "success" else "neutral" } })
	end
	return ui.column {
		gap = "normal",
		ui.row { class = "ca-update", align = "center", gap = "normal",
			ui.icon { name = "circle-arrow-up", style = { color = "warning" } },
			ui.column { grow = true, gap = "none",
				ui.text { "Update Moltis on your gateway", weight = "semibold" },
				ui.text { "This gateway cannot install or sign in coding agents yet. Update Moltis there, then reload.", size = "small", tone = "muted", wrap = true } },
			ui.button { "Reload", icon = "rotate-cw", small = true, variant = "outline", msg = { ca = "refresh" } } },
		#rows > 0 and settings_group { title = "Agents on this gateway", skin = skin, table.unpack(rows) },
	}
end

local function list_view(state: State, props: Props, skin: string): any
	if state.unsupported then return unsupported_view(state, skin) end
	local memberships: { any } = {}
	local others: { any } = {}
	for _, agent in state.agents do
		if agent.membership then
			table.insert(memberships, agent_row(state, agent, true))
		elseif props.variant ~= "memberships" then
			table.insert(others, agent_row(state, agent, false))
		end
	end
	if not state.loaded then
		return ui.row { gap = "small", align = "center",
			ui.icon { name = "loader-circle", size = "small", spin = true },
			ui.text { "Checking coding agents on your gateway…", size = "small", tone = "muted" } }
	end
	local open_all = props.variant == "memberships"
		and ui.button { "All coding agents", icon = "arrow-right", small = true, variant = "ghost", msg = { ca = "open_all" } }
	return ui.column {
		gap = "large",
		feedback(state),
		#memberships > 0 and settings_group {
			title = "Memberships",
			subtitle = "Use the plans you already pay for. The agent runs on your gateway and signs in there.",
			action = open_all,
			skin = skin,
			table.unpack(memberships),
		},
		#others > 0 and settings_group {
			title = "Other agents",
			subtitle = "These sign in with an API key or are set up on the gateway host.",
			skin = skin,
			table.unpack(others),
		},
		#memberships == 0 and #others == 0 and ui.text { "This gateway reports no coding agents.", size = "small", tone = "muted" },
	}
end

local function sign_in_view(state: State, props: Props): any
	local agent = find_for(state, props)
	if not agent then return ui.column {} end
	local phase = auth_phase(agent)
	local needed = not agent.authenticated or props.force == true or phase ~= nil or state.picking == agent.id
	if not needed or state.unsupported then return ui.column {} end
	-- As in Sheprd's chat, offer the methods straight away.
	local extra = details(state, agent, phase == nil and agent.installed and not installing(agent))
	return ui.column { shrink = false, style = { padding = { 8, 0 } }, ui.column {
		class = "ca-chat",
		gap = "small",
		ui.row { align = "center", gap = "normal",
			brand_tile(agent, 28),
			ui.column { grow = true, gap = "none",
				ui.text { if agent.authenticated then `Sign in to {agent.name} again` else `Sign in to {agent.name} to keep chatting`, weight = "semibold" },
				ui.text { if agent.membership then `Use your {agent.membership} plan or an API key. The agent signs in on your gateway.`
					else "The agent signs in on your gateway.", size = "small", tone = "muted", wrap = true } },
			ui.button { "Coding agents", icon = "settings", small = true, variant = "ghost", msg = { ca = "open_all" } } },
		feedback(state),
		not agent.installed and ui.row { gap = "small", table.unpack(actions(state, agent)) },
		table.unpack(extra),
	} }
end

local function resolve_skin(props: Props?, app: any): string
	local override = props and props.skin
	if override == "macos" or override == "windows" or override == "linux" then return override end
	local platform = app.window and app.window.platform
	if platform == "windows" or platform == "linux" then return platform end
	return "macos"
end

return mod {
	title = "Coding Agents",
	subscribe = { "provider/moltis" },

	styles = {
		[".ca-row"] = { padding = { 12, 16 } },
		[".ca-card"] = {
			background = "accent/6",
			border = true,
			border_color = "accent/30",
			radius = 10,
			padding = { 12, 14 },
		},
		[".ca-method"] = {
			background = "background",
			border = true,
			border_color = "border",
			radius = 8,
			padding = { 8, 12 },
		},
		[".ca-method:hover"] = { border_color = "accent" },
		[".ca-code"] = {
			background = "muted",
			border = true,
			border_color = "border",
			radius = 8,
			padding = { 8, 12 },
		},
		[".ca-update"] = {
			background = "warning/10",
			border = true,
			border_color = "warning/35",
			radius = 12,
			padding = { 14, 16 },
		},
		[".ca-chat"] = {
			background = "card",
			border = true,
			border_color = "accent/35",
			radius = 12,
			padding = { 14, 16 },
			shadow = "0 2px 8px #00000010",
		},
	},

	init = initial_state,

	update = function(state: State, msg: any, props: Props?)
		return handle(state, msg, props)
	end,

	view = function(state: State, app: any, props: Props?)
		if not props or not (app.moltis and app.moltis.connected) then return ui.column {} end
		if props.variant == "sign_in" then return sign_in_view(state, props) end
		return list_view(state, props, resolve_skin(props, app))
	end,
}
