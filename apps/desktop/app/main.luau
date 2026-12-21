-- Main chat window and native menu routing.

-- Chat and Terminal bypass the settings window's page switch.
local LEAVE_SERVERS = { to = "servers", msg = "leave-workspace" }
local LEAVE_CHANNELS = { to = "channels", msg = "leave-workspace" }

local MENUS: { { title: string, items: { any } } } = {
	{
		title = "Session",
		items = {
			{ label = "Command Palette…", msg = "toggle", to = "palette", shortcut = "secondary-k" },
			"-",
			{ label = "New Chat", msg = "new-chat", shortcut = "secondary-n" },
			{ label = "Refresh Sessions", msg = { refresh_sessions = true }, to = "provider:moltis", shortcut = "secondary-r" },
			"-",
			{ label = "Focus Session Search", msg = "focus-search", shortcut = "secondary-f" },
			"-",
			{ label = "Settings…", msg = { page = "settings" }, shortcut = "secondary-," },
		},
	},
	{
		title = "Workspace",
		items = {
			{ label = "Chat", msg = { page = "chat" }, shortcut = "secondary-1" },
			{ label = "Agents", msg = { page = "agents" }, shortcut = "secondary-2" },
			{ label = "Projects", msg = { page = "projects" }, shortcut = "secondary-3" },
			{ label = "Skills", msg = { page = "skills" }, shortcut = "secondary-4" },
			{ label = "MCP Servers", msg = { page = "mcp" }, shortcut = "secondary-5" },
			{ label = "Terminal", msg = { page = "terminal" }, shortcut = "secondary-6" },
			{ label = "Knowledge", msg = { page = "knowledge" } },
			"-",
			{ label = "Channels", msg = { page = "channels" }, shortcut = "secondary-7" },
			{ label = "Crons & Heartbeat", msg = { page = "crons" }, shortcut = "secondary-8" },
			{ label = "AI Providers", msg = { page = "providers" }, shortcut = "secondary-9" },
			{ label = "Connectors", msg = { page = "connectors" } },
			{ label = "Webhooks", msg = { page = "webhooks" } },
			{ label = "Hooks", msg = { page = "hooks" } },
			"-",
			{ label = "Monitoring & Metrics", msg = { page = "monitoring" } },
			{ label = "Logs", msg = { page = "logs" } },
			{ label = "Network Audit", msg = { page = "audit" } },
			{ label = "Nodes & Sandboxes", msg = { page = "nodes" } },
		},
	},
	{
		title = "Server",
		items = {
			{ label = "Servers & Connection…", msg = { page = "servers" }, shortcut = "secondary-shift-s" },
			"-",
			{ label = "Reconnect Now", msg = { retry = true }, to = "provider:moltis" },
			{ label = "Sign Out of This Server", msg = { sign_out = true }, to = "provider:moltis" },
		},
	},
	{
		title = "View",
		items = {
			{ label = "Toggle Dark Mode", command = "toggle-theme", shortcut = "secondary-shift-l" },
			{ label = "Toggle Sidebar", msg = "toggle-sidebar", shortcut = "secondary-b" },
		},
	},
	{
		title = "Window",
		items = {
			{ label = "Minimize", command = "minimize", shortcut = "secondary-m" },
			{ label = "Zoom", command = "maximize" },
		},
	},
}

type State = {
	sidebar: boolean,
	knowledge: boolean?,
	before_welcome: { width: number, height: number }?,
}

local function setup_window(state: State, m: any, phase: string?): any
	-- Reconnecting to an installed service can briefly report local_not_running.
	if not phase or phase == "connecting" or phase == "reconnecting" or m.phase.starting or m.phase.busy then
		return nil
	end
	local welcome = not state.knowledge and ((phase == "needs_login" and m.can_start_desktop)
		or ((phase == "onboarding" or phase == "local_not_running") and m.allows_local and not m.demo
			and not m.phase.error and m.phase.can_install ~= false))
	if not welcome and not state.before_welcome then return nil end
	return ui.row { height = 0, shrink = false,
		ui.view { name = "setup-window", props = if welcome then { welcome = true } else { restore = state.before_welcome } },
	}
end

local function knowledge_pane(inset: number, back_label: string): any
	return ui.column {
		grow = true, gap = "none",
		ui.row { height = 42, drag = true, align = "center", padding = "small",
			inset > 0 and ui.row { width = inset, shrink = false },
			ui.icon { "book-open" }, ui.text { "Knowledge", weight = "semibold" },
			ui.spacer(), ui.text { "Personal vault · This computer", tone = "muted" },
			ui.button { back_label, icon = "arrow-left", small = true, variant = "ghost", msg = { page = "chat" } } },
		ui.mount "moonbase:app",
	}
end

return mod {
	window = {
		titlebar = "hidden",
		traffic_lights = { x = 12, y = 11 },
		size = { width = 1400, height = 880 },
	},

	about = {
		version = "0.1",
		description = "Moltis Desktop: native Moonframe client for Moltis (All-in-One & Remote Assistant).",
		website = "https://moltis.org",
		copyright = "MIT licensed",
	},

	menus = MENUS,

	init = function(previous: State?)
		return { sidebar = previous == nil or previous.sidebar ~= false, before_welcome = previous and previous.before_welcome }
	end,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.before_welcome then
			state.before_welcome = state.before_welcome or msg.before_welcome
		elseif type(msg) == "table" and msg.restored_window then
			state.before_welcome = nil
		elseif msg == "toggle-sidebar" then
			state.sidebar = not state.sidebar
		elseif msg == "new-chat" then
			state.knowledge = false
			return state, {
				LEAVE_CHANNELS,
				LEAVE_SERVERS,
				{ to = "app:command", msg = "activate" },
				{ to = "provider:moltis", msg = { new_session = true } },
			}
		elseif msg == "focus-search" then
			state.sidebar = true
			return state, {
				LEAVE_CHANNELS,
				LEAVE_SERVERS,
				{ to = "app:command", msg = "activate" },
				{ to = "sidebar", msg = "focus-search" },
			}
		elseif type(msg) == "table" and type(msg.page) == "string" then
			if msg.page == "knowledge" then
				state.knowledge = true
				if msg.path then
					return state, {
						{ to = "moonbase:app", msg = { layout = "library" } },
						{ to = "moonbase:app", msg = { section = "all" } },
						{ to = "moonbase:app", msg = { open = msg.path } },
					}
				end
				return state
			elseif msg.page == "chat" then
				state.knowledge = false
				return state, { LEAVE_CHANNELS, LEAVE_SERVERS, { to = "app:command", msg = "activate" } }
			elseif msg.page == "terminal" then
				return state, { LEAVE_CHANNELS, LEAVE_SERVERS, { to = "app:window", msg = { open = "terminal" } } }
			end
			return state, { { to = "app:window", msg = { open = "settings-window", send = { page = msg.page, create = msg.create } } } }
		end
	end,

	view = function(state: State, app: any)
		local m = app.moltis
		local phase = m and m.phase and m.phase.kind
		local sizing = app.window.platform == "macos" and setup_window(state, m, phase)
		local inset = if app.window.platform == "macos" and not app.window.fullscreen then 74 else 0
		if m and (m.local_setup or phase == "onboarding" or phase == "local_not_running" or phase == "needs_login"
			or (phase == "connecting" and m.active_server and m.active_server.is_local)) then
			if state.knowledge then
				return ui.column {
					grow = true,
					gap = "none",
					sizing,
					knowledge_pane(inset, "Back"),
					ui.mount "palette",
					ui.mount "tray",
				}
			end
			return ui.column {
				grow = true,
				gap = "none",
				sizing,
				not m.local_setup and ui.row { height = 36, shrink = false, drag = true, align = "center", padding = "small",
					style = { background = if m.can_start_desktop or phase == "local_not_running" or phase == "onboarding" then "setup-bg" else nil },
					ui.spacer(),
					ui.button { "Knowledge", icon = "book-open", small = true, variant = "ghost", msg = { page = "knowledge" } } },
				ui.mount(if m.local_setup then "onboarding" else "chat"),
				ui.mount "palette",
				ui.mount "tray",
			}
		end
		return ui.column {
			grow = true,
			gap = "none",
			sizing,
			not state.sidebar and ui.row { height = 36, shrink = false, gap = "none", ui.mount "titlebar" },
			ui.hsplit {
				id = "workspace",
				divider = false,
				ui.pane {
					size = 288,
					min = 248,
					max = 400,
					fixed = true,
					visible = state.sidebar,
					class = "moltis-sidebar-pane",
					ui.mount "sidebar",
				},
				ui.pane {
					class = "moltis-main-pane",
					if state.knowledge then knowledge_pane(0, "Back to chat") else ui.mount "chat",
				},
			},
			ui.mount "palette",
			ui.mount "tray",
		}
	end,
}
