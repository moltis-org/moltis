-- Moltis Desktop shell: native titlebar (including Moonframe's live feedback
-- tool), cross-page approval banner, resizable sidebar, main workspace covering
-- full Moltis Web parity, global Command Palette (⌘K), macOS Dock badge & Menu
-- Bar status item, and bottom status bar.

local approval_banner = use "approval-banner"

local VALID_PAGES: { [string]: boolean } = {
	chat = true,
	agents = true,
	projects = true,
	skills = true,
	mcp = true,
	terminal = true,
	channels = true,
	connectors = true,
	crons = true,
	webhooks = true,
	hooks = true,
	providers = true,
	monitoring = true,
	logs = true,
	audit = true,
	nodes = true,
	settings = true,
	servers = true,
}

local MENUS: { { title: string, items: { any } } } = {
	{
		title = "Session",
		items = {
			{ label = "Command Palette…", msg = "toggle", to = "palette", shortcut = "secondary-k" },
			"-",
			{ label = "New Chat", msg = { new_session = true }, to = "provider:moltis", shortcut = "secondary-n" },
			{ label = "Refresh Sessions", msg = { refresh_sessions = true }, to = "provider:moltis", shortcut = "secondary-r" },
			"-",
			{ label = "Focus Session Search", msg = "focus-search", to = "sidebar", shortcut = "secondary-f" },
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
	page: string,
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
		local page = if previous and previous.page and VALID_PAGES[previous.page] then previous.page else "chat"
		local state: State = {
			sidebar = if previous and previous.sidebar ~= nil then previous.sidebar else true,
			page = page,
		}
		return state, { { to = "topic:nav/page", msg = page } }
	end,

	update = function(state: State, msg: any)
		if msg == "toggle-sidebar" then
			state.sidebar = not state.sidebar
		elseif type(msg) == "table" and type(msg.page) == "string" and VALID_PAGES[msg.page] then
			state.page = msg.page
			local sends: { any } = { { to = "topic:nav/page", msg = state.page } }
			if state.page ~= "chat" and state.page ~= "servers" and state.page ~= "terminal" then
				table.insert(sends, { to = state.page, msg = "load" })
			end
			return state, sends
		end
	end,

	view = function(state: State, app: any)
		local main_mod = if VALID_PAGES[state.page] then state.page else "chat"
		local m = app.moltis
		local approvals = (m and m.approvals) or {}
		local first_approval = approvals[1]
		local show_banner = main_mod ~= "chat" and #approvals > 0 and first_approval ~= nil

		return ui.column {
			grow = true,
			gap = "none",
			ui.row { height = 36, shrink = false, gap = "none", ui.mount "titlebar" },
			show_banner and approval_banner {
				count = #approvals,
				command = first_approval.command,
				approve = { answer = first_approval.sessionKey or "main", permission = first_approval.requestId, option = "approved" },
				deny = { answer = first_approval.sessionKey or "main", permission = first_approval.requestId, option = "denied" },
				to = "provider:moltis",
				open = { page = "chat" },
				open_to = "shell",
			},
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
					ui.mount(main_mod),
				},
			},
			ui.row { height = 26, shrink = false, gap = "none", ui.mount "status" },
			ui.mount "palette",
			ui.mount "tray",
		}
	end,
}
