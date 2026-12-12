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
			"-",
			{ label = "Channels", msg = { page = "channels" }, shortcut = "secondary-7" },
			{ label = "Crons & Heartbeat", msg = { page = "crons" }, shortcut = "secondary-8" },
			{ label = "LLM Providers", msg = { page = "providers" }, shortcut = "secondary-9" },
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
			{ label = "Toggle Sidebar", msg = "toggle-sidebar", shortcut = "secondary-b" },
			{ label = "Toggle Dark Mode", command = "toggle-theme", shortcut = "secondary-shift-l" },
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
}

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
		return { sidebar = previous == nil or previous.sidebar ~= false }
	end,

	update = function(state: State, msg: any)
		if msg == "toggle-sidebar" then
			state.sidebar = not state.sidebar
		elseif msg == "new-chat" then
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
			if msg.page == "chat" then
				return state, { LEAVE_CHANNELS, LEAVE_SERVERS, { to = "app:command", msg = "activate" } }
			elseif msg.page == "terminal" then
				return state, { LEAVE_CHANNELS, LEAVE_SERVERS, { to = "app:window", msg = { open = "terminal" } } }
			end
			return state, { { to = "app:window", msg = { open = "settings-window", send = { page = msg.page } } } }
		end
	end,

	view = function(state: State)
		return ui.column {
			grow = true,
			gap = "none",
			ui.row { height = 36, shrink = false, gap = "none", ui.mount "titlebar" },
			ui.hsplit {
				id = "workspace",
				divider = false,
				ui.pane {
					size = 264,
					min = 210,
					max = 400,
					fixed = true,
					visible = state.sidebar,
					class = "moltis-sidebar-pane",
					ui.mount "sidebar",
				},
				ui.pane {
					class = "moltis-main-pane",
					ui.mount "chat",
				},
			},
			ui.mount "palette",
			ui.mount "tray",
		}
	end,
}
