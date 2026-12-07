-- Sidebar: workspace navigation (Chat, Agents, Projects, Skills, MCP, Terminal),
-- New Chat action, local filter + server-side session search, Today/Earlier
-- grouped sessions, and server footer.

type State = {
	page: string,
	query: string,
	focus_search: boolean,
	searching: boolean,
	search_results: { any }?,
	search_error: string?,
}

local NAV_ITEMS: { { id: string, label: string, icon: string } } = {
	{ id = "chat", label = "Chat", icon = "message-square" },
	{ id = "agents", label = "Agents", icon = "bot" },
	{ id = "projects", label = "Projects", icon = "folder-git-2" },
	{ id = "skills", label = "Skills", icon = "sparkles" },
	{ id = "mcp", label = "MCP Servers", icon = "plug" },
	{ id = "terminal", label = "Terminal", icon = "terminal" },
}

local INTEGRATIONS_NAV: { { id: string, label: string, icon: string } } = {
	{ id = "channels", label = "Channels", icon = "radio" },
	{ id = "providers", label = "LLMs & Models", icon = "layers" },
	{ id = "crons", label = "Crons & Heartbeat", icon = "clock" },
	{ id = "connectors", label = "Connectors", icon = "cable" },
	{ id = "webhooks", label = "Webhooks", icon = "webhook" },
	{ id = "hooks", label = "Hooks", icon = "wrench" },
}

local SYSTEM_NAV: { { id: string, label: string, icon: string } } = {
	{ id = "monitoring", label = "Monitoring", icon = "activity" },
	{ id = "logs", label = "Logs", icon = "scroll-text" },
	{ id = "audit", label = "Network Audit", icon = "shield-check" },
	{ id = "nodes", label = "Nodes & Sandboxes", icon = "box" },
	{ id = "settings", label = "Settings", icon = "settings" },
}

local function matches(session: any, query: string): boolean
	if query == "" then
		return true
	end
	local q = string.lower(query)
	local title = string.lower(session.title or "")
	local preview = string.lower(session.preview or "")
	return string.find(title, q, 1, true) ~= nil or string.find(preview, q, 1, true) ~= nil
end

local function nav_row(item: { id: string, label: string, icon: string }, active: boolean): any
	return ui.row {
		key = "nav-" .. item.id,
		class = "sb-nav",
		state = if active then "active" else nil,
		align = "center",
		gap = "small",
		to = "shell",
		msg = { page = item.id },
		ui.icon {
			name = item.icon :: any,
			size = "small",
			class = if active then "sb-nav-icon-active" else "sb-session-icon",
		},
		ui.text {
			item.label,
			size = "small",
			weight = if active then "semibold" else "medium",
		},
	}
end

local function safe_key(raw: string): string
	local clean = string.gsub(raw, "[^%w_%-]", "_")
	if clean == "" then
		return "item"
	end
	return string.sub(clean, 1, 64)
end

local function session_row(session: any, selected: boolean): any
	return ui.row {
		key = safe_key(session.key),
		class = "sb-session",
		state = if selected then "active" else nil,
		align = "center",
		gap = "small",
		msg = { open_session = session.key },
		session.replying
			and ui.icon { name = "loader-circle", size = "small", spin = true, class = "sb-replying" }
			or ui.icon { name = "message-square", size = "small", class = "sb-session-icon" },
		ui.column {
			grow = true,
			gap = "none",
			ui.text {
				session.title or session.key,
				size = "small",
				weight = if selected or session.unread then "medium" else "normal",
				truncate = true,
			},
		},
		session.unread and not selected and ui.column { class = "sb-unread-dot", width = 6, height = 6, shrink = false },
	}
end

return mod {
	title = "Sidebar",
	subscribe = { "nav/page" },

	styles = {
		[".sb"] = { padding = { 10, 10 }, gap = 8 },
		[".sb-nav-group"] = { gap = 2, padding = { 0, 0, 6, 0 }, border = "bottom", border_color = "border" },
		[".sb-nav"] = { radius = 8, padding = { 6, 8 } },
		[".sb-nav:hover"] = { background = "row-hover" },
		[".sb-nav:active"] = { background = "row-active" },
		[".sb-nav-icon-active"] = { color = "accent" },
		[".sb-search"] = {
			background = "background",
			border = true,
			border_color = "border",
			radius = 8,
			padding = { 2, 8 },
			gap = 6,
		},
		[".sb-search-field"] = { background = "#00000000", border = "none", shadow = "none", padding = { 2, 0 } },
		[".sb-group"] = { padding = { 8, 6, 2, 6 }, color = "muted-foreground" },
		[".sb-session"] = { radius = 8, padding = { 6, 8 } },
		[".sb-session:hover"] = { background = "row-hover" },
		[".sb-session:active"] = { background = "row-active" },
		[".sb-session-icon"] = { color = "muted-foreground" },
		[".sb-replying"] = { color = "accent" },
		[".sb-unread-dot"] = { background = "accent", radius = 999 },
		[".sb-footer"] = {
			border = "top",
			border_color = "border",
			padding = { 10, 8, 4, 8 },
			gap = 8,
		},
		[".sb-footer-btn"] = { radius = 8, padding = { 6, 8 }, gap = 8 },
		[".sb-footer-btn:hover"] = { background = "row-hover" },
	},

	init = function(): State
		return {
			page = "chat",
			query = "",
			focus_search = false,
			searching = false,
			search_results = nil,
			search_error = nil,
		}
	end,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.topic == "nav/page" then
			state.page = msg.value or "chat"
		elseif msg == "focus-search" then
			state.focus_search = true
		elseif type(msg) == "table" and msg.msg == "search" then
			state.query = msg.value or ""
			state.focus_search = false
			if state.query == "" then
				state.search_results = nil
				state.search_error = nil
				state.searching = false
			end
		elseif msg == "submit-search" or (type(msg) == "table" and msg.msg == "submit-search") then
			local q = string.gsub(state.query, "^%s*(.-)%s*$", "%1")
			if q ~= "" then
				state.searching = true
				state.search_error = nil
				return state, {
					{
						to = "provider:moltis",
						msg = { rpc = "sessions.search", params = { query = q }, id = "sidebar-search" },
					},
				}
			end
		elseif type(msg) == "table" and msg.reply == "sidebar-search" then
			state.searching = false
			if msg.ok then
				local data = msg.data
				if type(data) == "table" and type(data.results) == "table" then
					state.search_results = data.results
				elseif type(data) == "table" then
					state.search_results = data
				else
					state.search_results = {}
				end
			else
				state.search_error = msg.error or "Search failed"
			end
		elseif msg == "clear-search" then
			state.query = ""
			state.focus_search = false
			state.search_results = nil
			state.search_error = nil
			state.searching = false
		elseif type(msg) == "table" and msg.open_session then
			return state, {
				{ to = "provider:moltis", msg = { select_session = msg.open_session } },
				{ to = "shell", msg = { page = "chat" } },
			}
		elseif msg == "new-chat" then
			return state, {
				{ to = "provider:moltis", msg = { new_session = true } },
				{ to = "shell", msg = { page = "chat" } },
			}
		end
	end,

	view = function(state: State, app: any)
		local m = app.moltis
		local sessions = (m and m.sessions) or {}
		local selected = m and m.selected_session or "main"
		local connected = m and m.connected == true

		local nav_rows: { any } = {}
		for _, item in NAV_ITEMS do
			table.insert(nav_rows, nav_row(item, state.page == item.id))
		end
		table.insert(nav_rows, ui.text { "Automation & Integrations", size = "small", weight = "medium", class = "sb-group" })
		for _, item in INTEGRATIONS_NAV do
			table.insert(nav_rows, nav_row(item, state.page == item.id))
		end
		table.insert(nav_rows, ui.text { "System", size = "small", weight = "medium", class = "sb-group" })
		for _, item in SYSTEM_NAV do
			table.insert(nav_rows, nav_row(item, state.page == item.id))
		end

		local list_children: { any } = {}
		if state.search_results ~= nil then
			table.insert(
				list_children,
				ui.row {
					align = "center",
					class = "sb-group",
					ui.text { `Search matches ({#state.search_results})`, size = "small", weight = "medium" },
					ui.spacer(),
					ui.button { icon = "x", small = true, variant = "ghost", msg = "clear-search", tooltip = "Clear search" },
				}
			)
			for _, hit in state.search_results do
				local key = hit.sessionKey or hit.session_key or hit.key or ""
				local label = hit.label or hit.title or key
				local snippet = hit.snippet or hit.text or ""
				table.insert(
					list_children,
					ui.column {
						key = safe_key("hit-" .. key .. "-" .. tostring(hit.messageIndex or hit.index or "")),
						class = "sb-session",
						gap = "none",
						msg = { open_session = key },
						ui.text { label, size = "small", weight = "medium", truncate = true },
						snippet ~= "" and ui.text { snippet, size = "small", tone = "muted", truncate = true },
					}
				)
			end
			if #state.search_results == 0 then
				table.insert(
					list_children,
					ui.column {
						padding = "normal",
						align = "center",
						ui.text { "No message matches found", size = "small", tone = "muted" },
					}
				)
			end
		else
			local today_rows: { any } = {}
			local earlier_rows: { any } = {}
			for _, session in sessions do
				if matches(session, state.query) then
					local row = session_row(session, state.page == "chat" and session.key == selected)
					if session.recency == "today" then
						table.insert(today_rows, row)
					else
						table.insert(earlier_rows, row)
					end
				end
			end
			if #today_rows > 0 then
				table.insert(list_children, ui.text { "Today", size = "small", weight = "medium", class = "sb-group" })
				for _, row in today_rows do
					table.insert(list_children, row)
				end
			end
			if #earlier_rows > 0 then
				table.insert(list_children, ui.text { "Earlier", size = "small", weight = "medium", class = "sb-group" })
				for _, row in earlier_rows do
					table.insert(list_children, row)
				end
			end
			if #list_children == 0 then
				table.insert(
					list_children,
					ui.column {
						padding = "normal",
						align = "center",
						ui.text {
							if state.query ~= "" then "Press Enter to search full history" else "No chats yet",
							size = "small",
							tone = "muted",
							wrap = true,
						},
					}
				)
			end
		end

		local owner_name = m and m.identity and m.identity.owner_name
		local server_name = m and m.active_server and m.active_server.name or "Choose server"
		local dot_state = if connected then "connected" else "offline"

		return ui.column {
			class = "sb",
			grow = true,
			ui.column {
				grow = true,
				scroll = true,
				gap = "small",
				ui.column {
					class = "sb-nav-group",
					shrink = false,
					table.unpack(nav_rows),
				},
				ui.button {
					"New Chat",
					icon = "plus",
					variant = "primary",
					msg = "new-chat",
					disabled = not connected,
				},
				ui.row {
					class = "sb-search",
					align = "center",
					ui.icon {
						name = if state.searching then "loader-circle" else "search",
						size = "small",
						spin = state.searching,
						class = "sb-session-icon",
					},
					ui.input {
						id = "session-search",
						value = state.query,
						placeholder = "Filter or Enter to search…",
						change = "search",
						submit = "submit-search",
						keys = { escape = "clear-search" },
						focus = state.focus_search,
						grow = true,
						class = "sb-search-field",
					},
				},
				state.search_error and ui.text { state.search_error, size = "small", tone = "danger", wrap = true },
				ui.column {
					gap = "none",
					table.unpack(list_children),
				},
			},
			ui.column {
				class = "sb-footer",
				shrink = false,
				ui.row {
					class = "sb-footer-btn",
					align = "center",
					to = "shell",
					msg = { page = "servers" },
					tooltip = "Switch server or connection mode",
					ui.column { class = "conn-dot", state = dot_state, width = 8, height = 8, shrink = false },
					ui.column {
						grow = true,
						gap = "none",
						ui.text {
							owner_name or server_name,
							size = "small",
							weight = "medium",
							truncate = true,
						},
						owner_name and ui.text { server_name, size = "small", tone = "muted", truncate = true },
					},
					ui.icon { name = "server", size = "small", class = "sb-session-icon" },
				},
			},
		}
	end,
}
