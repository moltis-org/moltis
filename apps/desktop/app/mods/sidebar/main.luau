-- A single navigation surface for the active server. Only layout choices and
-- pins survive a reconnect. Search results and history belong to one connection.
local menu = use "menu"
local relative_time = use "relative-time"

local colors = { "sb-folder", "sb-green", "sb-gold", "accent" }
local function initial(previous: any): any
	return {
		preferences = (previous and previous.preferences) or {},
		projects = {}, requests = {}, history = {}, cursor = 0,
		query = "", request = 0, filter = "all", migrating = {}, server_pins = {},
	}
end

local function rpc(s: any, method: string, params: any): any
	s.request += 1
	if method == "sessions.search" then s.search_id = s.request end
	return { to = "provider:moltis", msg = {
		rpc = method, params = params, expected_generation = s.generation,
		id = { method = method, generation = s.generation, epoch = s.epoch, request = s.request },
	} }
end

local function clear_search(s: any)
	s.search = false
	s.query = ""
	s.results = nil
	s.error = nil
	s.searching = false
	s.search_id = nil
end

local function sync(s: any, m: any)
	if not m then return s end
	local server = m.active_server and m.active_server.id or ""
	if s.server ~= server or s.generation ~= m.generation then
		s = initial(s)
		s.server, s.generation, s.epoch = server, m.generation, m.data_epoch
		if not s.preferences[server] then
			s.preferences[server] = {
				pins = {},
				folded = {}, expanded = {},
			}
		end
	end
	if s.epoch ~= m.data_epoch then
		s.epoch = m.data_epoch
		s.migrating = {}
		clear_search(s)
	end
	if not m.connected then return s end
	local key = m.selected_session
	local folder = m.selected_session_info and m.selected_session_info.project_id
	if folder and (key ~= s.selected or folder ~= s.selected_folder) then
		s.preferences[server].expanded[folder] = true
	end
	s.selected_folder = folder
	if key and key ~= s.selected then
		local available = { [key] = true }
		for _, session in m.sessions or {} do available[session.key] = true end
		for i = #s.history, 1, -1 do
			if not available[s.history[i]] then
				table.remove(s.history, i)
				if i <= s.cursor then s.cursor -= 1 end
			end
		end
		s.selected = key
		s.menu, s.target, s.rename = nil, nil, nil
	end
	if key and s.history[s.cursor] ~= key then
		while #s.history > s.cursor do table.remove(s.history) end
		table.insert(s.history, key)
		if #s.history > 100 then table.remove(s.history, 1) end
		s.cursor = #s.history
	end
	-- Import only pins belonging to this server. Older gateways omit pinned.
	local legacy = s.preferences[server].pins
	local imports = {}
	s.server_pins = {}
	for _, session in m.sessions or {} do
		local k = session.key
		s.server_pins[k] = session.pinned
		if session.pinned then
			legacy[k] = nil
		elseif session.pinned == false and legacy[k] and not s.migrating[k] then
			s.migrating[k] = true
			local request = rpc(s, "sessions.organize", { key = k, pinned = true })
			request.msg.id.import_pin = k
			table.insert(imports, request)
		end
	end
	if #imports > 0 then return s, imports end
	return s
end

local function reply(s: any, msg: any)
	local id = msg.reply
	local method = id.method
	if id.generation ~= s.generation or id.epoch ~= s.epoch then return s end
	if method == "sessions.search" and s.search_id ~= id.request then return s end
	if method == "sessions.search" then s.searching = false end
	if not msg.ok then
		if method == "sessions.patch" or method == "sessions.organize" or method == "sessions.search" then
			s.error = msg.error or "Could not update chats"
		end
		return s
	end
	local data = msg.data or {}
	if method == "sessions.search" then
		s.results = data.results or data
	elseif method == "sessions.patch" or method == "sessions.organize" then
		if id.import_pin and data.pinned == true then s.preferences[s.server].pins[id.import_pin] = nil end
		s.error = nil
		return s, { { to = "provider:moltis", msg = { refresh_sessions = true, expected_generation = s.generation } } }
	end
	return s
end

local function update(s: any, msg: any)
	local action = if type(msg) == "table" then msg else {}
	if action.topic == "provider/moltis" then return sync(s, action.value) end
	if type(action.reply) == "table" then return reply(s, msg) end
	local prefs = s.preferences[s.server]
	if action.folders and action.generation == s.generation then
		s.projects = action.folders
		local labels = {}
		for i, folder in s.projects do
			labels[folder.id] = { label = folder.label, color = colors[(i - 1) % #colors + 1] }
		end
		return s, { { to = "chat", msg = { project_labels = labels, generation = s.generation } } }
	elseif action.requests and action.generation == s.generation then
		s.requests = action.requests
	elseif msg == "focus-search" then
		s.search, s.focus = true, true
	elseif msg == "clear-search" then
		clear_search(s)
	elseif action.msg == "search" then
		s.query, s.focus = action.value or "", false
		s.results, s.error, s.searching, s.search_id = nil, nil, false, nil
	elseif msg == "submit-search" or action.msg == "submit-search" then
		local q = string.match(s.query, "^%s*(.-)%s*$")
		if q and q ~= "" then
			s.searching, s.error = true, nil
			return s, { rpc(s, "sessions.search", { query = q }) }
		end
	elseif action.open_session or action.step or msg == "new-chat" then
		if action.step then
			if not s.history[s.cursor + action.step] then return s end
			s.cursor += action.step
		end
		clear_search(s)
		s.filter = "all"
		local selection = if msg == "new-chat" then { new_session = true }
			else { select_session = action.open_session or s.history[s.cursor] }
		selection.expected_generation = s.generation
		return s, { { to = "provider:moltis", msg = selection }, { to = "shell", msg = { page = "chat" } } }
	elseif action.fold and prefs then
		prefs.folded[action.fold] = not prefs.folded[action.fold]
	elseif action.folder and prefs then
		prefs.expanded[action.folder] = action.expand
	elseif action.menu then
		s.rename = nil
		s.menu = action.menu
		s.target = action.key
		s.label = action.label
	elseif msg == "dismiss" then
		s.menu, s.target = nil, nil
	elseif msg == "dismiss-error" then
		s.error = nil
	elseif msg == "cancel-rename" then
		s.rename = nil
	elseif action.msg == "rename" then
		s.label = action.value
	elseif msg == "save-rename" or action.msg == "save-rename" then
		local label = string.match(s.label or "", "^%s*(.-)%s*$")
		local key = s.rename
		s.rename = nil
		if key and label and label ~= "" then
			return s, { rpc(s, "sessions.patch", { key = key, label = label }) }
		end
	elseif action.pick then
		local pick, key = action.pick, s.target
		s.menu = nil
		if pick == "unread" or pick == "running" or pick == "all" or pick == "archived" then
			clear_search(s)
			s.filter = pick
		elseif pick == "palette" then
			return s, { { to = "palette", msg = "open" } }
		elseif pick == "pin" and key and prefs then
			if s.server_pins[key] ~= nil then
				local pin = not (s.server_pins[key] or prefs.pins[key])
				prefs.pins[key] = nil
				return s, { rpc(s, "sessions.organize", { key = key, pinned = pin }) }
			end
			prefs.pins[key] = not prefs.pins[key] or nil
		elseif pick == "rename" and key then
			s.rename = key
		elseif pick == "move" and key then
			s.menu = "move"
		elseif key and string.sub(pick, 1, 8) == "project:" then
			local id = string.sub(pick, 9)
			if prefs and id ~= "" then prefs.expanded[id] = true end
			return s, { rpc(s, if s.server_pins[key] == nil then "sessions.patch" else "sessions.organize", { key = key, projectId = id }) }
		elseif (pick == "archive" or pick == "restore") and key then
			return s, { rpc(s, "sessions.patch", { key = key, archived = pick == "archive" }) }
		elseif string.sub(pick, 1, 7) == "server:" then
			local id = string.sub(pick, 8)
			if id ~= s.server then
				return s, { { to = "servers", msg = { connect_server = id, generation = s.generation } } }
			end
		elseif string.sub(pick, 1, 5) == "page:" then
			return s, { { to = "shell", msg = { page = string.sub(pick, 6) } } }
		end
	end
	return s
end

local function text(value: string, size: number?, color: string?, weight: string?): any
	return ui.text { value, style = { font_size = size or 14, color = color or "sb-ink" },
		truncate = true, weight = weight }
end

local function icon(name: string, color: string?, small: boolean?): any
	return ui.icon { name = name, style = { font_size = if small then 12 else 17, color = color or "sb-dim" } }
end

local function control(symbol: string, tip: string, msg: any, to: string?, disabled: boolean?): any
	return ui.button { icon = symbol, variant = "ghost", tooltip = tip,
		msg = msg, to = to, disabled = disabled, class = "sb-button" }
end

local function popover(trigger: any, items: { any }, align: string?, side: string?): any
	return ui.popover { open = true, dismiss = "dismiss", width = 218, gap = 3,
		side = side or "bottom", align = align or "start",
		content = menu { items = items, event = "pick" }, trigger }
end

local function chat_row(s: any, session: any, mode: string): any
	local key = session.key
	local active = s.selected == key
	local title = session.title or key
	if s.rename == key then
		return ui.input { id = "sidebar-rename", value = s.label, focus = true, change = "rename",
			submit = "save-rename", keys = { escape = "cancel-rename" } }
	end
	local options = { menu = "options", key = key, label = title }
	local archived = mode == "archived"
	local row = ui.row {
		class = "sb-row", height = if mode == "tree" then 30 else 32, shrink = false,
		state = if active then "active" else nil, align = "center", style = { gap = 9 },
		context = options,
		msg = if archived then options else { open_session = key },
		mode == "pin" and icon("message-circle"),
		ui.column { grow = true, text(title, 13.5, if active then "sb-accent" else nil,
			if active or session.unread then "medium" else "normal") },
		if active or archived then control("ellipsis", "Chat options", options)
		elseif session.unread then ui.column { class = "sb-unread", width = 6, height = 6 }
		elseif mode == "recent" and session.elapsed_seconds and session.updated_at ~= 0 then
			relative_time { seconds = session.elapsed_seconds, compact = true, size = "small" }
		else nil,
	}
	if s.target ~= key then return row end
	if s.menu == "move" then
		local choices = { { id = "project:", label = "No project", icon = "folder-minus" } }
		for _, p in s.projects do
			table.insert(choices, { id = "project:" .. p.id, label = p.label, icon = "folder" })
		end
		return popover(row, choices)
	elseif s.menu == "options" then
		local pinned = session.pinned or s.preferences[s.server].pins[key]
		return popover(row, if archived then { { id = "restore", label = "Restore chat", icon = "archive-restore" } } else {
			{ id = "pin", label = if pinned then "Unpin chat" else "Pin chat", icon = if pinned then "pin-off" else "pin" },
			{ id = "rename", label = "Rename", icon = "pencil" },
			{ id = "move", label = "Move to project", icon = "folder" },
			{ id = "archive", label = "Archive", icon = "archive" },
		})
	end
	return row
end

local function activity(s: any, m: any, sessions: any): ({ any }, number)
	local rows, count = {}, 0
	local function add(glyph: any, title: string, detail: string, message: any, running: boolean?, to: string?)
		table.insert(rows, ui.row { class = "sb-row", height = 49, shrink = false, align = "center",
			msg = message, to = to, glyph,
			ui.column { grow = true, style = { gap = 2 },
				text(title, 13.7, nil, "medium"), text(detail, 12.2, if running then "accent" else "sb-dim") },
			running and ui.icon { name = "loader-circle", spin = true, size = "small", style = { color = "accent" } },
		})
	end
	local artwork = { telegram = "Telegram", discord = "Discord", slack = "Slack", matrix = "Matrix" }
	for _, request in s.requests do
		local n, kind = request.count, request.type
		count += n
		local glyph = if artwork[kind] then ui.image { src = "../onboarding/art/" .. kind .. ".png",
			width = 30, height = 30, fit = "contain" } else icon("radio")
		add(glyph, (artwork[kind] or kind) .. " requests", if n == 1 then "1 sender needs approval" else `{n} senders need approval`,
			{ page = "channels" }, false, "shell")
	end
	local waiting = {}
	for _, approval in m.approvals or {} do
		waiting[approval.sessionKey or "main"] = true
	end
	for _, session in sessions do
		local review = waiting[session.key]
		if review or session.replying then
			local glyph = ui.row { width = 30, height = 30, align = "center", justify = "center",
				style = { background = "sb-active", radius = 9 }, icon("terminal", "sb-accent") }
			add(glyph, session.title or session.key, if review then "Needs your approval" else "Running",
				{ open_session = session.key }, not review)
		end
	end
	return rows, count
end

local function nav(label: string, symbol: string, msg: any, to: string?, badge: any?): any
	return ui.row { class = "sb-row", height = 33, shrink = false, align = "center",
		msg = msg, to = to, icon(symbol, "sb-ink"),
		text(label, 14, nil, if msg == "new-chat" then "semibold" else "normal"), ui.spacer(), badge }
end

local function content(s: any, m: any): { any }
	local prefs = s.preferences[s.server] or { pins = {}, expanded = {}, folded = {} }
	local sessions = m.sessions or {}
	local rows = {}
	local function add(row: any)
		table.insert(rows, row)
	end
	local function section(name: string, extra: any?, closed: any?): boolean
		local folded = prefs.folded[name]
		add(ui.row { class = "sb-group", height = 43, shrink = false, align = "center",
			ui.row { grow = true, msg = { fold = name }, align = "center", gap = "small",
				text(name, 12.4, "sb-dim", "semibold"), icon(if folded then "chevron-right" else "chevron-down", nil, true) },
			extra, folded and closed })
		return not folded
	end
	local function empty(message: string)
		add(ui.row { class = "sb-row", height = 32, align = "center", text(message, 13, "sb-dim") })
	end
	if s.search or s.filter ~= "all" then
		local titles = { unread = "Unread", running = "Running", archived = "Archived chats" }
		local archived = s.filter == "archived" and not s.search
		local matches = {}
		local q = string.lower(s.query)
		if s.results then
			local seen = {}
			for _, hit in s.results do
				local key = hit.sessionKey or hit.session_key or hit.key
				if key and not seen[key] then
					table.insert(matches, { key = key, title = hit.label or hit.title or hit.snippet or key })
					seen[key] = true
				end
			end
		else
			for _, session in (if archived then m.archived_sessions or {} else sessions) do
				local matched = if s.search then string.find(string.lower(session.title or ""), q, 1, true)
					or string.find(string.lower(session.preview or ""), q, 1, true)
					else archived or (s.filter == "running" and session.replying) or (s.filter == "unread" and session.unread)
				if matched then table.insert(matches, session) end
			end
		end
		local heading = if s.search then (if s.results then "Search matches" else "Chats") else titles[s.filter]
		if section(heading, not s.search and control("x", "Clear filter", { pick = "all" })) then
			for _, session in matches do add(chat_row(s, session, if archived then "archived" else "recent")) end
			if #matches == 0 then empty(if s.search then "No matching chats" else "Nothing here yet") end
		end
		return rows
	end

	local updates, count = activity(s, m, sessions)
	add(nav("New chat", "square-pen", "new-chat", nil, text("⌘N", 12, "sb-dim")))
	add(nav("Agents", "bot", { page = "agents" }, "shell"))
	add(nav("Channels", "radio", { page = "channels" }, "shell", count > 0 and ui.row {
		class = "sb-badge", height = 19, align = "center", justify = "center", text(tostring(count), 11, "accent", "semibold") }))
	add(nav("Automations", "calendar-clock", { page = "crons" }, "shell"))
	add(nav("Knowledge", "book-open", { page = "knowledge" }, "shell"))
	local more = nav("More", "layout-grid", { menu = "more" })
	add(if s.menu == "more" then popover(more, {
		{ id = "palette", label = "Jump to…", icon = "search", shortcut = "cmd-k" },
		{ id = "page:skills", label = "Skills", icon = "sparkles" },
		{ id = "page:connectors", label = "Connectors", icon = "cable" },
		{ id = "page:mcp", label = "MCP Servers", icon = "plug" },
		{ id = "page:terminal", label = "Terminal", icon = "terminal" },
		{ id = "page:monitoring", label = "Monitoring", icon = "activity" },
		"separator", { id = "archived", label = "Archived chats", icon = "archive" },
	}) else more)
	if #updates > 0 and section("Activity", nil, text(if #updates == 1 then "1 update" else `{#updates} updates`, 12, "accent")) then
		for _, row in updates do add(row) end
	end
	local pinned, groups, recents = {}, {}, {}
	for _, p in s.projects do groups[p.id] = {} end
	for _, session in sessions do
		if session.pinned or prefs.pins[session.key] then
			table.insert(pinned, session)
		elseif groups[session.project_id] then
			table.insert(groups[session.project_id], session)
		else
			table.insert(recents, session)
		end
	end
	if #pinned > 0 and section("Pinned") then
		for _, session in pinned do add(chat_row(s, session, "pin")) end
	end
	if section("Projects", control("plus", "New project", { page = "projects", create = true }, "shell")) then
		for i, p in s.projects do
			local expanded = prefs.expanded[p.id]
			local children = groups[p.id]
			add(ui.row { class = "sb-row", height = 32, align = "center", shrink = false,
				msg = { folder = p.id, expand = not expanded }, context = { pick = "page:projects" },
				icon(if expanded then "folder-open" else "folder", colors[(i - 1) % #colors + 1]),
				ui.column { grow = true, text(p.label, 14, nil, if expanded then "semibold" else "normal") },
				icon(if expanded then "chevron-down" else "chevron-right", nil, true) })
			if expanded then
				local nested = {}
				for _, session in children do table.insert(nested, chat_row(s, session, "tree")) end
				add(ui.row { gap = "none", shrink = false, ui.column { width = 18 },
					ui.column { grow = true, class = "sb-tree", gap = "none",
						#nested == 0 and ui.row { class = "sb-row", height = 30, align = "center", text("No chats", 13, "sb-dim") },
						table.unpack(nested) } })
			end
		end
		if #s.projects == 0 then
			add(ui.row { class = "sb-row", height = 32, align = "center", to = "shell", msg = { page = "projects" },
				icon("folder"), text("Browse projects", 13.5, "sb-dim") })
		end
	end
	if section("Recents", control("plus", "New chat", "new-chat")) then
		for _, session in recents do add(chat_row(s, session, "recent")) end
		if #recents == 0 then empty("No recent chats") end
	end
	return rows
end

local function brand(s: any, m: any): any
	local trigger = ui.row { align = "center", msg = { menu = "servers" }, tooltip = "Switch server",
		ui.image { src = "../onboarding/art/mascot-v2.png", width = 30, height = 30, fit = "contain" },
		text("Moltis", 20, nil, "semibold"), icon("chevron-down", nil, true) }
	if s.menu ~= "servers" then return trigger end
	local choices = {}
	for _, server in m.servers or {} do
		table.insert(choices, { id = "server:" .. server.id, label = server.name,
			icon = if server.is_local then "laptop" else "server", checked = server.id == s.server })
	end
	if #choices > 0 then table.insert(choices, "separator") end
	table.insert(choices, { id = "page:servers", label = "Manage servers", icon = "settings-2" })
	return popover(trigger, choices)
end

local function profile(s: any, m: any): any
	local server = m.active_server or {}
	local owner = (m.identity and m.identity.owner_name) or "You"
	local initials = ""
	for word in string.gmatch(owner, "%S+") do
		initials ..= string.sub(word, 1, (utf8.offset(word, 2) or (#word + 1)) - 1)
		if utf8.len(initials) == 2 then break end
	end
	local settings = control("settings", "Settings", { page = "settings" }, "shell")
	if s.menu == "profile" then
		settings = popover(settings, {
			{ id = "page:settings", label = "Settings", icon = "settings" },
			{ id = "page:servers", label = "Switch server", icon = "server" },
			{ id = "archived", label = "Archived chats", icon = "archive" },
		}, "end", "top")
	end
	return ui.row { class = "sb-footer", height = 63, shrink = false, align = "center",
		ui.row { grow = true, align = "center", msg = { menu = "profile" },
			ui.row { width = 31, height = 31, style = { radius = 16, background = "#684835" },
				align = "center", justify = "center", text(string.upper(initials), 12, "#ffffff", "medium") },
			ui.column { grow = true, style = { gap = 2 }, text(owner, 13.5, nil, "medium"),
				ui.row { align = "center", gap = "small",
					ui.column { width = 6, height = 6, style = { radius = 3, background = if m.connected then "sb-green" else "warning" } },
					text(if server.is_local then "This Mac" else server.name or "Offline", 12, "sb-dim") } } },
		settings }
end

return mod {
	title = "Sidebar",
	subscribe = { "provider/moltis" },
	init = initial,
	update = update,
	styles = {
		[".sb"] = { padding = { 0, 11 }, gap = 0 },
		[".sb-row"] = { padding = { 0, 11 }, gap = 11, radius = 8 },
		[".sb-row:hover"] = { background = "sb-hover" },
		[".sb-row:active"] = { background = "sb-active" },
		[".sb-button"] = { color = "sb-dim", background = "#00000000", font_size = 16, width = 26, height = 26, padding = { 0, 0 } },
		[".sb-group"] = { padding = { 14, 5, 4, 10 }, gap = 5 },
		[".sb-tree"] = { border = "left", border_color = "sb-line", padding = { 0, 0, 0, 8 } },
		[".sb-unread"] = { background = "accent", radius = 3 },
		[".sb-badge"] = { background = "sb-badge", radius = 12, padding = { 0, 6 } },
		[".sb-footer"] = { border = "top", border_color = "sb-line", padding = { 0, 5, 0, 10 } },
		[".sb-search"] = { background = "background", radius = 9, padding = { 2, 6, 2, 10 } },
		[".sb-field"] = { background = "#00000000", border = "none", shadow = "none", padding = { 2, 0 } },
	},
	view = function(s: any, app: any)
		local m = app.moltis or {}
		local window = app.window or {}
		local inset = if window.platform == "macos" and not window.fullscreen then 74 else 0
		local filter = control("list-filter", "Filter chats", { menu = "filter" })
		return ui.column { class = "sb", grow = true, gap = "none",
			ui.row { height = 45, shrink = false, drag = true, align = "center", gap = "none",
				ui.row { width = inset },
				control("panel-left", "Toggle sidebar (⌘B)", "toggle-sidebar", "shell"),
				ui.spacer(),
				control("chevron-left", "Back", { step = -1 }, nil, s.cursor <= 1),
				control("chevron-right", "Forward", { step = 1 }, nil, s.cursor >= #s.history) },
			ui.row { height = 49, shrink = false, align = "center", style = { padding = { 0, 4, 6, 6 }, gap = 5 },
				brand(s, m),
				ui.spacer(),
				if s.menu == "filter" then popover(filter, {
					{ id = "all", label = "All chats", checked = s.filter == "all" },
					{ id = "unread", label = "Unread", checked = s.filter == "unread" },
					{ id = "running", label = "Running", checked = s.filter == "running" },
				}, "end") else filter,
				control("search", "Search chats", if s.search then "clear-search" else "focus-search") },
			s.search and ui.row { class = "sb-search", align = "center", shrink = false, gap = "small",
				ui.icon { name = if s.searching then "loader-circle" else "search", spin = s.searching, size = "small" },
				ui.input { id = "session-search", value = s.query, placeholder = "Filter or Enter to search…",
					change = "search", submit = "submit-search", keys = { escape = "clear-search" },
					focus = s.focus, grow = true, class = "sb-field" },
				control("x", "Clear search", "clear-search") },
			s.error and ui.row { align = "center", ui.text { s.error, tone = "danger", wrap = true, size = "small" },
				control("x", "Dismiss", "dismiss-error") },
			ui.column { scroll = true, grow = true, gap = "none", table.unpack(content(s, m)) },
			profile(s, m) }
	end,
}
