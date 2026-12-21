-- Global Command Palette (⌘K): jump to any workspace page, switch to any
-- recent chat session, or trigger quick actions from anywhere in the app.

local palette = use "command-palette"

type State = {
	open: boolean,
}

local PAGES: { { id: string, label: string, icon: string, shortcut: string?, group: string, keywords: string? } } = {
	{ id = "page:chat", label = "Chat", icon = "message-square", shortcut = "⌘1", group = "Workspace", keywords = "messages conversation assistant" },
	{ id = "page:agents", label = "Agents & Personas", icon = "bot", shortcut = "⌘2", group = "Workspace", keywords = "soul files presets acp" },
	{ id = "page:projects", label = "Projects", icon = "folder-git-2", shortcut = "⌘3", group = "Workspace", keywords = "repos worktree codebase" },
	{ id = "page:skills", label = "Skills & ClawHub", icon = "sparkles", shortcut = "⌘4", group = "Workspace", keywords = "plugins registry" },
	{ id = "page:mcp", label = "MCP Servers", icon = "plug", shortcut = "⌘5", group = "Workspace", keywords = "tools protocol stdio sse" },
	{ id = "page:terminal", label = "Terminal", icon = "terminal", shortcut = "⌘6", group = "Workspace", keywords = "shell bash zsh" },
	{ id = "page:channels", label = "Channels", icon = "radio", shortcut = "⌘7", group = "Integrations", keywords = "telegram discord slack matrix whatsapp signal nostr otp" },
	{ id = "page:knowledge", label = "Knowledge", icon = "book-open", group = "Navigation", keywords = "notes library journal workspace vault" },
	{ id = "page:crons", label = "Crons & Heartbeat", icon = "clock", shortcut = "⌘8", group = "Integrations", keywords = "schedule timer jobs" },
	{ id = "page:providers", label = "AI Providers", icon = "layers", shortcut = "⌘9", group = "Integrations", keywords = "llm openai anthropic gemini ollama api key" },
	{ id = "page:connectors", label = "Connectors", icon = "cable", group = "Integrations", keywords = "caldav gmail himalaya sync" },
	{ id = "page:webhooks", label = "Webhooks", icon = "webhook", group = "Integrations", keywords = "http ingest hmac" },
	{ id = "page:hooks", label = "Lifecycle Hooks", icon = "wrench", group = "Integrations", keywords = "before tool call" },
	{ id = "page:monitoring", label = "Monitoring & Metrics", icon = "activity", group = "System", keywords = "tokens usage cost telemetry" },
	{ id = "page:logs", label = "Logs", icon = "scroll-text", group = "System", keywords = "tracing debug errors" },
	{ id = "page:audit", label = "Network Audit", icon = "shield-check", group = "System", keywords = "proxy allow deny domains" },
	{ id = "page:nodes", label = "Nodes & Sandboxes", icon = "box", group = "System", keywords = "docker container images pairing" },
	{ id = "page:settings", label = "Settings", icon = "settings", shortcut = "⌘,", group = "System", keywords = "profile env memory security vault config toml" },
	{ id = "page:servers", label = "Servers & Connection", icon = "server", shortcut = "⌘⇧S", group = "System", keywords = "local remote ssh mdns daemon" },
}

local ACTIONS: { { id: string, label: string, icon: string, shortcut: string?, group: string } } = {
	{ id = "act:new-chat", label = "New Chat Session", icon = "plus", shortcut = "⌘N", group = "Actions" },
	{ id = "act:toggle-sidebar", label = "Toggle Sidebar", icon = "panel-left", shortcut = "⌘B", group = "Actions" },
	{ id = "act:reconnect", label = "Reconnect to Daemon", icon = "rotate-cw", group = "Actions" },
	{ id = "act:refresh-sessions", label = "Refresh Sessions", icon = "refresh-cw", shortcut = "⌘R", group = "Actions" },
}

return mod {
	title = "Command Palette",

	init = function(): State
		return { open = false }
	end,

	update = function(state: State, msg: any)
		if msg == "open" or msg == "toggle" then
			state.open = msg == "open" or not state.open
			if state.open then
				return state, { { to = "app:command", msg = "activate" } }
			end
		elseif msg == "close" then
			state.open = false
		elseif type(msg) == "table" and type(msg.run) == "string" then
			state.open = false
			local cmd = msg.run
			local page = string.match(cmd, "^page:(.+)$")
			if page then
				return state, { { to = "shell", msg = { page = page } } }
			end
			local session_key = string.match(cmd, "^session:(.+)$")
			if session_key then
				return state, {
					{ to = "provider:moltis", msg = { select_session = session_key } },
					{ to = "shell", msg = { page = "chat" } },
				}
			end
			if cmd == "act:new-chat" then
				return state, {
					{ to = "provider:moltis", msg = { new_session = true } },
					{ to = "shell", msg = { page = "chat" } },
				}
			elseif cmd == "act:toggle-sidebar" then
				return state, { { to = "shell", msg = "toggle-sidebar" } }
			elseif cmd == "act:reconnect" then
				return state, { { to = "provider:moltis", msg = { retry = true } } }
			elseif cmd == "act:refresh-sessions" then
				return state, { { to = "provider:moltis", msg = { refresh_sessions = true } } }
			elseif cmd == "act:enter-demo" then
				return state, {
					{ to = "provider:moltis", msg = { enter_demo = true } },
					{ to = "shell", msg = { page = "chat" } },
				}
			elseif cmd == "act:exit-demo" then
				return state, { { to = "provider:moltis", msg = { exit_demo = true } } }
			end
		end
	end,

	view = function(state: State, app: any)
		if not state.open then
			return ui.column { height = 0 }
		end
		local commands: { any } = {}
		local is_demo = app.moltis and app.moltis.demo == true
		table.insert(commands, {
			id = if is_demo then "act:exit-demo" else "act:enter-demo",
			label = if is_demo then "Exit Demo Mode" else "Enter Demo Mode (Offline Preview)",
			icon = "sparkles",
			group = "Actions",
		})
		for _, a in ACTIONS do
			table.insert(commands, a)
		end
		for _, p in PAGES do
			table.insert(commands, p)
		end
		local sessions = (app.moltis and app.moltis.sessions) or {}
		local limit = math.min(#sessions, 12)
		for i = 1, limit do
			local s = sessions[i]
			table.insert(commands, {
				id = "session:" .. s.key,
				label = s.title or s.key,
				detail = s.preview,
				icon = "message-square",
				group = "Recent Chats",
			})
		end
		return palette {
			id = "moltis-palette",
			open = true,
			commands = commands,
			placeholder = "Jump to a page, chat session, or command…",
			dismiss = "close",
			event = "run",
			width = 580,
			rows = 12,
		}
	end,
}
