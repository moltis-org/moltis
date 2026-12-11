-- Session navigation for the main chat window.

type State = {
	generation: number?,
	query: string,
	focus_search: boolean,
	searching: boolean,
	search_results: { any }?,
	search_error: string?,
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

local function initial_state(): State
	return {
		query = "",
		focus_search = false,
		searching = false,
		search_results = nil,
		search_error = nil,
	}
end

return mod {
	subscribe = { "provider/moltis" },
	title = "Sidebar",

	styles = {
		[".sb"] = { padding = { 10, 10 }, gap = 8 },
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
	},

	init = initial_state,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				state = initial_state()
				state.generation = msg.value.generation
				return state
			end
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
			}
		elseif msg == "new-chat" then
			return state, {
				{ to = "provider:moltis", msg = { new_session = true } },
			}
		end
	end,

	view = function(state: State, app: any)
		local m = app.moltis
		local sessions = (m and m.sessions) or {}
		local selected = m and m.selected_session or "main"
		local connected = m and m.connected == true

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
					local row = session_row(session, session.key == selected)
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

		return ui.column {
			class = "sb",
			grow = true,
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
				scroll = true,
				grow = true,
				gap = "none",
				table.unpack(list_children),
			},
			ui.row {
				class = "sb-footer",
				ui.button {
					"Settings",
					icon = "settings",
					variant = "ghost",
					to = "shell",
					msg = { page = "settings" },
				},
			},
		}
	end,
}
