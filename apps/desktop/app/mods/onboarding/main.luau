-- The local gateway owns configuration. Only identity and the initial chat
-- model are drafts until Finish. All other pages read back saved settings.
local pages = {
	security = { "Security", "Protect your assistant", "Add a password or passkey before sharing access." },
	import = { "Import", "Bring your setup along", "Choose what to copy from your other assistants. Your originals stay in place." },
	llm = { "AI provider", "Choose your AI provider", "Connect a provider or run a model locally." },
	voice = { "Voice", "Talk with your assistant", "Choose how Moltis listens and speaks. You can use either on its own." },
	skills = { "Skills", "What should Moltis help with?", "Choose the skills you want available in your chats." },
	remote = { "Remote access", "Access Moltis anywhere", "Keep Moltis local or connect through a private network." },
	channel = { "Channel", "Chat where you already are", "Connect one or more messaging apps, or stick with the desktop app." },
	identity = { "Identity", "Meet your assistant", "Choose what to call each other and give your assistant a personality." },
	summary = { "Summary" },
}
local sources = {
	{ "openclaw", "OpenClaw" }, { "claude", "Claude Code" }, { "codex", "Codex CLI" }, { "hermes", "Hermes" }, { "exports", "Other AI" },
}
local imports = {
	{ "identity", "Identity", "identity_available" }, { "providers", "Provider keys", "providers_available" },
	{ "memory", "Memory", "has_memory", "memory_available" }, { "skills", "Skills", "skills_count", "commands_count" },
	{ "mcp_servers", "MCP servers", "has_mcp_servers", "mcp_servers_count" },
	{ "sessions", "Chats", "sessions_count" }, { "channels", "Channels", "channels_available" },
	{ "credentials", "Credentials", "has_credentials" }, { "workspace_files", "Workspace files", "workspace_files_available" },
}
local networks = {
	{ "tailscale", "Tailscale" }, { "netbird", "NetBird" }, { "cloudflare-tunnel", "Cloudflare Tunnel" }, { "ngrok", "ngrok" },
}
local channels = {
	{ "telegram", "Telegram" }, { "whatsapp", "WhatsApp" }, { "discord", "Discord" },
	{ "slack", "Slack" }, { "matrix", "Matrix" }, { "msteams", "Microsoft Teams", "teams" },
}
local logos = {
	anthropic = "claude", google = "gemini", gemini = "gemini", openrouter = "openrouter",
	ollama = "ollama", openai = "openai", ["openai-codex"] = "openai", mistral = "mistral",
}

local function trim(value: string?): string
	return (string.gsub(value or "", "^%s*(.-)%s*$", "%1"))
end

local function review_state(): any
	return { range = "all", chats = {}, picked = {}, ideas = {}, filter = "All", page = 1, unavailable = 0, suggest = false }
end

local function initial(): any
	return {
		steps = { "llm", "skills", "remote", "channel", "identity", "summary" },
		step = "llm", reached = 1, serial = 0, pending = {}, failed = {}, results = {},
		selected = {}, imported = {}, histories = {}, review = review_state(), draft = {}, saving = false, secret = "",
	}
end

local function target(s: any, msg: any): any
	msg.server_id, msg.expected_generation, msg.expected_epoch = s.server, s.generation, s.epoch
	return { to = "provider:moltis", msg = msg }
end

local function request(s: any, key: string, method: string, params: any?): any
	s.serial += 1
	s.pending[key] = s.serial
	s.failed[key] = nil
	local msg: any = { id = { key = key, generation = s.generation, epoch = s.epoch, sequence = s.serial } }
	if string.sub(method, 1, 1) == "/" then
		msg.http = { path = method, method = if params then "POST" else "GET", body = params }
	else
		msg.rpc, msg.params = method, params or {}
	end
	return target(s, msg)
end

local function catalog(s: any): { any }
	return {
		request(s, "llm", "providers.available"), request(s, "channel", "channels.status"),
		request(s, "identity", "agent.identity.get"), request(s, "skills", "skills.bundled.categories"),
	}
end

local function discover(s: any): { any }
	local actions = catalog(s)
	table.insert(actions, request(s, "flags", "/api/gon"))
	table.insert(actions, request(s, "security", "/api/auth/status"))
	return actions
end

local function build_steps(s: any): { any }
	local flags = s.results.flags or {}
	local auth = s.results.security or {}
	local steps, actions = {}, {}
	if auth.setup_required or (auth.auth_disabled and auth.localhost_only == false) then
		table.insert(steps, "security")
	end
	for _, source in sources do
		local id = source[1]
		if flags[id .. "_detected"] then
			s.source = s.source or id
			if id ~= "exports" then
				table.insert(actions, request(s, id, if id == "openclaw" then "openclaw.scan" else id .. ".detect"))
			end
		end
	end
	if s.source then
		table.insert(steps, "import")
		table.insert(actions, request(s, "history", "history.scan"))
	end
	table.insert(steps, "llm")
	if flags.voice_enabled then
		table.insert(steps, "voice")
		table.insert(actions, request(s, "voice", "voice.providers.all"))
	end
	for _, key in { "skills", "remote", "channel", "identity", "summary" } do table.insert(steps, key) end
	s.steps, s.step, s.discovered = steps, steps[1], true
	return actions
end

local function load_networks(s: any): { any }
	local actions = { request(s, "security", "/api/auth/status") }
	for _, net in networks do
		table.insert(actions, request(s, net[1], "/api/" .. net[1] .. "/status"))
	end
	return actions
end

local function navigate(s: any, step: string): { any }
	s.step, s.error, s.secret, s.keyFor, s.confirm, s.voiceKind = step, nil, "", nil, nil, nil
	s.reached = math.max(s.reached, table.find(s.steps, step) or 1)
	if step == "remote" then return load_networks(s) end
	return {}
end

local function provider_list(s: any): { any }
	local data = s.results.llm or {}
	return data.providers or data
end

local function model_for(m: any, provider: string?): any
	local fallback
	for _, model in m.models or {} do
		if not provider or model.provider == provider then
			if model.id == m.active_model then return model end
			if not fallback or model.preferred or (model.recommended and not fallback.preferred) then fallback = model end
		end
	end
	return fallback
end

local function selected_model(s: any, m: any): any
	return model_for(m, s.provider) or model_for(m, nil)
end

local function ready(s: any): boolean
	return trim(s.draft.owner) ~= "" and trim(s.draft.agent) ~= ""
end

local function busy(s: any): boolean
	return s.saving or s.pending.write ~= nil
end

local function memory_page(review: any): any
	local size, indices = 5, {}
	local counts = { All = #review.ideas, Selected = 0 }
	local categories, valid = {}, true
	for i, idea in review.ideas do
		if not counts[idea.category] then table.insert(categories, idea.category) end
		counts[idea.category] = (counts[idea.category] or 0) + 1
		if idea.approved then
			counts.Selected += 1
			if trim(idea.text) == "" then valid = false end
		end
		if review.filter == "All" or review.filter == idea.category or (review.filter == "Selected" and idea.approved) then
			table.insert(indices, i)
		end
	end
	table.sort(categories)
	table.insert(categories, 1, "All")
	table.insert(categories, "Selected")
	local pages = math.max(1, math.ceil(#indices / size))
	local current = math.clamp(review.page, 1, pages)
	local visible, checked = {}, #indices > 0
	for pos = (current - 1) * size + 1, math.min(current * size, #indices) do
		local i = indices[pos]
		table.insert(visible, i)
		checked = checked and review.ideas[i].approved == true
	end
	return { visible = visible, checked = checked, categories = categories, counts = counts, current = current,
		pages = pages, canSave = valid and counts.Selected > 0 }
end

local function complete_write(s: any, data: any): { any }
	if s.step == "skills" then return { request(s, "skills", "skills.bundled.categories") } end
	if s.step == "voice" then
		s.keyFor = nil
		return { request(s, "voice", "voice.providers.all") }
	end
	if s.step == "remote" then
		s.confirm = nil
		return load_networks(s)
	end
	if s.step == "import" then
		local review = s.review
		if #review.ideas > 0 and data.memories ~= nil then
			local summary = tostring(data.memories) .. " saved · " .. tostring(data.skipped) .. " already saved"
			s.histories[s.source] = summary
			if data.memory_errors > 0 then
				s.error = "Some memories could not be saved. Check your selection and retry."
			else
				review.page, review.filter = 1, "All"
				for i = #review.ideas, 1, -1 do
					if review.ideas[i].approved then table.remove(review.ideas, i) end
				end
			end
			return {}
		end
		if data.imported ~= nil then
			s.histories[s.source] = tostring(data.imported) .. " chats imported · " .. tostring(data.skipped)
				.. " skipped · " .. tostring(data.failed) .. " failed"
			if (data.changed or 0) > 0 then s.error = "Some chats changed or disappeared. Refresh to review them again." end
			if data.memory_errors > 0 then s.error = "Some chats could not be reviewed." end
			if review.suggest then
				review.ideas, review.limited = data.suggestions or {}, data.limited
				if #review.ideas == 0 then s.histories[s.source] ..= " · No new suggestions" end
			end
			return { target(s, { refresh_sessions = true }) }
		end
		local total = data.total_imported or 0
		for _, result in data.categories or {} do
			if not data.total_imported then total += (result.items_imported or 0) + (result.items_updated or 0) end
			if result.errors and #result.errors > 0 then s.error = result.errors[1] end
		end
		if total > 0 then
			s.imported[s.source] = total
			if s.selected.identity then s.draft = {} end
			s.selected = {}
			local actions = catalog(s)
			table.insert(actions, target(s, { refresh_models = true }))
			return actions
		end
		s.error = s.error or "Nothing new was imported."
	end
	return {}
end

local function reply(s: any, msg: any): { any }
	local id = msg.reply
	if type(id) ~= "table" or id.generation ~= s.generation or id.epoch ~= s.epoch
		or not id.sequence or s.pending[id.key] ~= id.sequence then return {} end
	local key = id.key
	s.pending[key] = nil
	local data = if type(msg.data) == "table" then msg.data else {}
	if not msg.ok or (key == "write" and (data.error or data.ok == false)) then
		local reason = msg.error or data.error
		s.failed[key] = if type(reason) == "string" then reason else "Couldn’t load this setting."
		if key == "write" then s.error = s.failed[key] end
		if key == "identity" then
			s.draft.agent = s.draft.agent or s.agent or "Moltis"
			s.draft.owner = s.draft.owner or s.owner or ""
		end
	elseif key == "preview" then
		local review = s.review
		for _, chat in data.chats or {} do table.insert(review.chats, chat) end
		review.after = data.next
		review.unavailable += (data.failed or 0) + (data.skipped or 0)
	elseif key == "write" then
		return complete_write(s, data)
	elseif key == "identity" then
		local d = s.draft
		d.agent = d.agent or (if data.name == "moltis" then "Moltis" elseif trim(data.name) ~= "" then data.name else s.agent or "Moltis")
		d.owner = d.owner or data.user_name or s.owner or ""
		d.emoji = d.emoji or data.emoji or "🦀"
		d.theme = d.theme or data.theme or "Warm and concise"
	elseif key == "flags" then
		s.results.flags = { voice_enabled = data.voice_enabled, exports_detected = data.exports_detected, codex_detected = data.codex_detected,
			claude_detected = data.claude_detected, hermes_detected = data.hermes_detected, openclaw_detected = data.openclaw_detected }
	else
		s.results[key] = data
	end
	if not s.discovered and not s.pending.flags and not s.pending.security then return build_steps(s) end
	return {}
end

local function secure(auth: any): boolean
	return auth ~= nil and not auth.setup_required and not auth.auth_disabled
		and (auth.has_password == true or auth.has_passkeys == true or auth.setup_complete == true)
end

local function update(s: any, msg: any)
	if type(msg) == "table" and msg.topic == "provider/moltis" then
		local m = msg.value
		if not m or not m.local_setup then return initial() end
		local server = m.active_server and m.active_server.id
		if s.generation ~= m.generation or s.epoch ~= m.data_epoch or s.server ~= server then
			s = initial()
			s.generation, s.epoch, s.server = m.generation, m.data_epoch, server
			s.agent, s.owner = (m.identity or {}).name, (m.identity or {}).owner_name
			return s, discover(s)
		end
		return s
	elseif type(msg) == "table" and msg.reply then
		return s, reply(s, msg)
	elseif type(msg) == "table" and msg.error and msg.generation == s.generation and msg.epoch == s.epoch then
		s.error, s.saving = msg.error, false
		return s
	end
	if not s.server or busy(s) or not s.discovered then return s end
	if s.editor then
		if msg ~= "done" then return s end
		local editor = s.editor
		s.editor = nil
		if editor == "providers" then
			local refresh = { { to = editor, msg = "leave-setup" }, request(s, "llm", "providers.available"), target(s, { refresh_models = true }) }
			if table.find(s.steps, "voice") then table.insert(refresh, request(s, "voice", "voice.providers.all")) end
			return s, refresh
		end
		return s, { { to = editor, msg = "leave-workspace" }, request(s, "channel", "channels.status") }
	end
	local event = if type(msg) == "table" then msg else {}
	local action = event.msg or msg
	local index = table.find(s.steps, s.step) or 1
	local auth = s.results.security or {}
	if action == "finish" and s.step == "summary" and ready(s) and not auth.setup_required then
		s.saving, s.error = true, nil
		local d = s.draft
		return s, { { to = "provider:moltis", msg = {
			finish_setup = { name = trim(d.agent), user_name = trim(d.owner), emoji = d.emoji and trim(d.emoji), theme = d.theme and trim(d.theme), model = event.model },
			generation = s.generation, epoch = s.epoch,
		} } }
	elseif event.jump then
		local i = table.find(s.steps, event.jump)
		if i and i <= s.reached and (i < #s.steps or ready(s)) and not auth.setup_required then
			s.reviewing = s.reached == #s.steps and i < #s.steps
			return s, navigate(s, event.jump)
		end
	elseif action == "next" or action == "back" then
		if action == "next" and (auth.setup_required or (s.step == "identity" and not ready(s))) then return s end
		local step = if s.reviewing then "summary" else s.steps[index + (if action == "next" then 1 else -1)]
		if step and (step ~= "summary" or ready(s)) then
			s.reviewing = false
			return s, navigate(s, step)
		end
	elseif action == "refresh" then
		if s.step == "remote" then return s, load_networks(s) end
		return s, { request(s, "security", "/api/auth/status") }
	elseif action == "retry" then
		if s.step == "voice" then return s, { request(s, "voice", "voice.providers.all") } end
		return s, catalog(s)
	elseif action == "secret" then
		s.secret = event.value or ""
	elseif s.step == "identity" and table.find({ "owner", "agent", "theme", "emoji" }, action) then
		s.draft[action] = event.value or ""
	elseif s.step == "llm" and event.provider then
		if event.provider ~= "" then s.provider = event.provider end
		if event.configure then
			s.editor = "providers"
			return s, { { to = "providers", msg = { setup_provider = event.provider, oauth = event.oauth,
				generation = s.generation, epoch = s.epoch, server_id = s.server } } }
		end
	elseif s.step == "channel" and event.channel then
		s.editor = "channels"
		return s, { { to = "channels", msg = if event.channel == "" then "load"
			else { action = "new-channel", generation = s.generation, setup_type = event.channel } } }
	elseif s.step == "skills" and action == "expand" then
		s.expanded = not s.expanded
	elseif s.step == "skills" and event.category and not s.pending.skills then
		s.error = nil
		return s, { request(s, "write", "skills.bundled.toggle_category", { category = event.category, enabled = event.enable }) }
	elseif s.step == "voice" then
		s.error = nil
		if event.voice and not s.pending.voice then
			if event.key then
				s.keyFor, s.secret = event.voice, ""
			else
				return s, { request(s, "write", "voice.provider.toggle", { provider = event.voice, type = event.kind, enabled = event.enable }) }
			end
		elseif action == "save-key" and s.keyFor and trim(s.secret) ~= "" then
			local key = trim(s.secret)
			s.secret = ""
			return s, { request(s, "write", "voice.config.save_key", { provider = s.keyFor, api_key = key }) }
		elseif action == "close" then
			s.keyFor, s.secret = nil, ""
		elseif event.kind then
			s.voiceKind = if event.kind == "main" then nil else event.kind
		end
	elseif s.step == "import" then
		s.error = nil
		local review = s.review
		if event.source then
			s.source, s.selected, s.review = event.source, {}, review_state()
			s.pending.preview, s.failed.preview = nil, nil
		elseif action == "learn" then
			review.suggest = not review.suggest
		elseif event.range then
			review.range = event.range
			if event.range == "chosen" then
				review.chats, review.picked, review.after, review.unavailable = {}, {}, nil, 0
				return s, { request(s, "preview", "history.preview", { source = s.source }) }
			end
		elseif action == "more-chats" and review.after and not s.pending.preview then
			return s, { request(s, "preview", "history.preview", { source = s.source, after = review.after }) }
		elseif event.chat then
			local chat = review.chats[event.chat]
			if chat then review.picked[chat.key] = if review.picked[chat.key] then nil else chat.revision end
		elseif event.memoryFilter then
			review.filter, review.page = event.memoryFilter, 1
		elseif action == "previous-ideas" or action == "next-ideas" then
			local page = memory_page(review)
			review.page = math.clamp(page.current + (if action == "next-ideas" then 1 else -1), 1, page.pages)
		elseif action == "toggle-page" then
			local page = memory_page(review)
			for _, i in page.visible do review.ideas[i].approved = not page.checked end
			review.page = memory_page(review).current
		elseif event.idea then
			local idea = review.ideas[event.idea]
			if idea then idea.approved = not idea.approved end
			review.page = memory_page(review).current
		elseif type(action) == "string" and string.sub(action, 1, 5) == "edit:" then
			local idea = review.ideas[tonumber(string.sub(action, 6))]
			if idea then idea.text = event.value or "" end
		elseif action == "skip-ideas" then
			review.ideas, review.filter, review.page = {}, "All", 1
		elseif action == "save-ideas" and memory_page(review).canSave then
			local approved = {}
			for _, idea in review.ideas do
				if idea.approved then table.insert(approved, { key = idea.key, id = idea.id, text = idea.text }) end
			end
			if #approved > 0 then return s, { request(s, "write", "history.remember", { items = approved }) } end
		elseif action == "history" and #review.ideas == 0 then
			local options: any = { suggest = review.suggest, recent = review.range == "recent" }
			if review.range == "chosen" then
				if not next(review.picked) then return s end
				options.selection = review.picked
			end
			return s, { request(s, "write", "history.import", { source = s.source, memory = false, review = options }) }
		elseif event.field then
			s.selected[event.field] = if s.selected[event.field] then nil else true
		elseif action == "import" and next(s.selected) and not s.imported[s.source] then
			return s, { request(s, "write", s.source .. ".import", s.selected) }
		end
	elseif s.step == "remote" then
		s.error = nil
		if event.network then
			s.confirm = event.network
		elseif action == "close" then
			s.confirm = nil
		elseif action == "apply" and (s.confirm == "tailscale" or s.confirm == "netbird") then
			local status = s.results[s.confirm] or {}
			local off = status.mode == "serve" or status.mode == "funnel"
			if off or secure(auth) then
				return s, { request(s, "write", "/api/" .. s.confirm .. "/configure", { mode = if off then "off" else "serve" }) }
			end
		end
	end
	return s
end

local bg, panel, edge, ink, dim, orange = "setup-bg", "setup-panel", "setup-edge", "setup-ink", "setup-muted", "setup-accent"
local colors = {
	{ "setup-peach", "setup-peach-bg" }, { "setup-indigo", "setup-indigo-bg" }, { "setup-blue", "setup-blue-bg" },
	{ "setup-pink", "setup-pink-bg" }, { "setup-mint", "setup-mint-bg" }, { "setup-purple", "setup-purple-bg" },
}

local function text(label: string, size: number?, color: string?, weight: string?, wrap: boolean?): any
	return ui.text { label, style = { font_size = size or 15, color = color or ink },
		weight = weight, truncate = not wrap, wrap = wrap == true }
end

local function icon(name: string, color: string?): any
	return ui.icon { name = name, style = { color = color or ink }, size = "normal" }
end

local function art(name: string, w: number, h: number?): any
	return ui.image { src = "art/" .. name .. ".png", width = w, height = h or w, fit = "contain" }
end

local function tile(symbol: string, n: number): any
	local color = colors[(n - 1) % #colors + 1]
	return ui.row { width = 38, height = 38, shrink = false, align = "center", justify = "center",
		style = { background = color[2], radius = 11 }, ui.icon { name = symbol, size = "large", style = { color = color[1] } } }
end

local function button(label: string, msg: any, primary: boolean?, arrow: string?): any
	local color = if not msg then "setup-disabled" elseif primary then "#23150d" else ink
	return ui.row { msg = msg, class = if msg then "setup-action" else nil, accessibility_label = label,
		align = "center", justify = "center", height = 42, shrink = false,
		style = { padding = { 0, 19 }, gap = 10, background = if primary and msg then "setup-fill" else panel,
			radius = 11, border = not primary, border_color = edge },
		arrow == "back" and icon("arrow-left", color),
		text(label, 15, color, "semibold"),
		arrow == "next" and icon("arrow-right", color),
	}
end

local function link(label: string, msg: any): any
	return ui.row { msg = msg, class = "setup-action", align = "center", gap = "small", accessibility_label = label,
		text(label, 14, orange, "semibold"), icon("chevron-right", orange) }
end

local function grid(items: { any }, width: number): any
	local rows = {}
	local cols = if width >= 536 and #items > 1 then 2 else 1
	for i = 1, #items, cols do
		table.insert(rows, ui.row { style = { gap = 12 }, shrink = false,
			ui.column { width = (width - (cols - 1) * 12) / cols, items[i] },
			cols == 2 and items[i+1] and ui.column { grow = true, items[i+1] },
		})
	end
	return ui.column { style = { gap = 11 }, shrink = false, table.unpack(rows) }
end

local function switch(on: boolean): any
	return ui.row { width = 37, height = 22, shrink = false, align = "center", justify = if on then "end" else "start",
		style = { background = if on then "setup-fill" else "setup-track", radius = 11, padding = 3 },
		ui.row { width = 16, height = 16, style = { radius = 8, background = "#ffffff" } } }
end

local function card(image: any, title: string, description: string?, msg: any, checked: boolean?, toggle: boolean?): any
	local active = checked and not toggle
	return ui.row { height = 72, align = "center", shrink = false, class = if msg then "setup-card" else nil,
		msg = msg, accessibility_label = title,
		style = { padding = { 0, 16 }, gap = 14, border = true, radius = 13,
			border_color = if active then "setup-fill" else edge, background = if active then "setup-selected" else panel },
		image,
		ui.column { grow = true, style = { gap = 3 }, text(title, 15, ink, "medium"),
			description and text(description, 13, dim) },
		if toggle then switch(checked == true) elseif checked then icon("circle-check", orange)
		elseif checked == false and msg then icon("circle", "setup-disabled") elseif msg then icon("chevron-right", dim) else nil,
	}
end

local function group(label: string, more: any?): any
	return ui.row { align = "center", height = 23, text(label, 14, dim, "medium"), ui.spacer(), more }
end

local function field(s: any, key: string, label: string, hint: string): any
	return ui.column { style = { gap = 8 },
		text(label, 14, ink, "semibold"),
		ui.input { id = "setup-" .. key, value = s.draft[key] or "", placeholder = hint, change = key,
			style = { background = panel, color = ink, padding = { 12, 14 }, border = true, border_color = edge, radius = 10, font_size = 15 },
			focus = key == "owner", submit = "next" },
	}
end

local function identity(s: any, width: number): any
	return ui.column { style = { gap = 20 },
		grid({
			field(s, "owner", "Your name", "What should I call you?"), field(s, "agent", "Assistant name", "Moltis"),
			field(s, "emoji", "Emoji", "🦀"), field(s, "theme", "Personality", "Warm and concise"),
		}, width),
		ui.row { align = "center", justify = "center", gap = "small", icon("globe", dim),
			text("Use this computer’s time zone when available.", 14, dim) },
	}
end

local function provider_name(p: any): string
	return p.displayName or p.display_name or p.name or p.id
end

local function providers(s: any, m: any, width: number): any
	local model = selected_model(s, m)
	local byName, found, other = {}, {}, {}
	local function choice(p: any): any
		local name = p.name or p.id
		local match = model_for(m, name)
		local oauth = (p.authType or p.auth_type) == "oauth"
		local hint = if match then match.displayName or match.id elseif oauth then "Sign in with your account"
			elseif name == "ollama" then "Local models" elseif p.configured then "Check configuration" else "API key"
		return card(if logos[name] then art(logos[name], 39) else tile("layers", 3), provider_name(p), hint,
			{ provider = name, configure = not match, oauth = oauth and not p.configured }, model ~= nil and model.provider == name)
	end
	for _, p in provider_list(s) do
		local name = p.name or p.id
		if name then
			byName[name] = p
			if p.configured or model_for(m, name) then table.insert(found, choice(p)) end
		end
	end
	for _, name in { "anthropic", "google", "gemini", "openrouter", "ollama", "openai-codex", "openai", "mistral" } do
		local p = byName[name]
		if p and not p.configured and not model_for(m, name) and #other < (if #found > 0 then 4 else 6) then table.insert(other, choice(p)) end
	end
	return ui.column { style = { gap = 11 },
		#found > 0 and group("Found on this computer"),
		if #found == 1 then found[1] elseif #found > 1 then grid(found, width) else nil,
		group(if #found > 0 then "Other providers" else "AI providers", link("More providers", { provider = "", configure = true })),
		grid(other, width),
	}
end

local function voice(s: any, width: number): any
	local data = s.results.voice or {}
	if s.keyFor then
		return ui.column { style = { gap = 12 },
			text("Connect " .. s.keyFor, 16, ink, "semibold"),
			ui.input { secret = true, value = if s.secret == "" then "" else nil, placeholder = "API key", change = "secret", submit = "save-key" },
			ui.row { button("Cancel", "close"), ui.spacer(), button("Save key", trim(s.secret) ~= "" and "save-key", true) },
		}
	end
	if not s.voiceKind then
		local rows = {}
		for i, kind in { "stt", "tts" } do
			local active = {}
			for _, p in data[kind] or {} do
				if p.available and p.enabled then table.insert(active, p.name or p.id) end
			end
			table.insert(rows, card(tile(if i == 1 then "mic" else "volume-2", if i == 1 then 2 else 1),
				if i == 1 then "Voice input" else "Spoken replies",
				if #active > 0 then table.concat(active, ", ") elseif i == 1 then "Turn speech into text" else "Read answers aloud",
				{ kind = kind }, #active > 0, true))
		end
		return ui.column { style = { gap = 14 }, rows[1], rows[2],
			ui.row { justify = "center", align = "center", gap = "small", icon("audio-lines", dim),
				text("Choose a voice provider for each option.", 14, dim) } }
	end
	local kind = s.voiceKind
	local items = {}
	for _, p in data[kind] or {} do
		local configure = not p.available and p.category == "cloud"
		local enabled = p.enabled == true and p.available == true
		local hint = if configure then "Add API key" elseif not p.available then "Unavailable"
			elseif p.category == "cloud" then "Cloud" else "On this computer"
		table.insert(items, card(tile(if kind == "stt" then "mic" else "volume-2", if kind == "stt" then 2 else 1),
			p.name or p.id, hint, (p.available or configure) and { voice = p.id, kind = kind, enable = not enabled, key = configure },
			enabled, p.available == true))
	end
	return ui.column { style = { gap = 14 },
		group(if kind == "stt" then "Voice input" else "Spoken replies", link("Voice overview", { kind = "main" })),
		grid(items, width),
		#items == 0 and text("No voice providers available.", 14, dim),
	}
end

local function skills(s: any, width: number): any
	local items = {}
	local symbols = { apple = "laptop", audio = "music", development = "code", creative = "palette", email = "mail",
		["autonomous-ai-agents"] = "bot", ["data-science"] = "chart-bar", devops = "terminal", github = "git-branch",
		research = "book-open", productivity = "calendar-check", ["note-taking"] = "notebook" }
	local categories = (s.results.skills or {}).categories or {}
	for i, category in categories do
		if i > 6 and not s.expanded then break end
		local name = string.gsub(category.name, "[-_]", " ")
		name = string.gsub(name, "^%l", string.upper)
		table.insert(items, card(tile(symbols[category.name] or "layers", i), name,
			tostring(category.count or 0) .. (if category.count == 1 then " skill" else " skills"),
			{ category = category.name, enable = not category.enabled }, category.enabled, true))
	end
	return ui.column { style = { gap = 10 }, group("Bundled skills", #categories > 6 and link(
		if s.expanded then "Show fewer" else "Show all " .. tostring(#categories), "expand")), grid(items, width),
		#items == 0 and text("No bundled skills found.", 14, dim) }
end

local function channel_names(s: any): { string }
	local data = s.results.channel or {}
	local names = {}
	for _, ch in data.channels or data do
		local name = ch.type
		for _, def in channels do
			if def[1] == ch.type then name = def[2] end
		end
		if name and not table.find(names, name) then table.insert(names, name) end
	end
	return names
end

local function channel(s: any, width: number): any
	local names, items = channel_names(s), {}
	for _, ch in channels do
		local configured = table.find(names, ch[2]) ~= nil
		table.insert(items, card(art(ch[3] or ch[1], 38), ch[2], if configured then "Configured" else nil,
			{ channel = if configured then "" else ch[1] }, if configured then true else nil))
	end
	return ui.column { style = { gap = 11 },
		group("Messaging apps", link("All channels", { channel = "" })), grid(items, width) }
end

local function web(m: any, label: string, path: string): any
	return m.web_url and ui.row { class = "setup-action", align = "center", gap = "small",
		to = "app:open", msg = m.web_url .. path, text(label, 14, orange, "medium"), icon("external-link", orange) }
end

local function security(s: any, m: any): any
	local auth = s.results.security
	return ui.column { style = { gap = 16 },
		card(tile("shield-check", 5), if secure(auth) then "Protected" else "Set up sign-in",
			"Use the secure browser prompt for passwords and passkeys.", nil, secure(auth)),
		ui.row { align = "center", web(m, "Open security setup", "/"), ui.spacer(), button("Check again", "refresh") },
	}
end

local function remote(s: any, m: any, width: number): any
	local items = {}
	local auth = s.results.security
	for i, net in networks do
		local key = net[1]
		local status = s.results[key] or {}
		local on = status.enabled or status.mode == "serve" or status.mode == "funnel"
		local private = i <= 2
		local usable = private and (on or (status[key .. "_up"] and secure(auth)))
		local hint = if s.pending[key] then "Checking…" elseif on then "Enabled" elseif s.failed[key] then "Unavailable"
			elseif not private then "Public tunnel" elseif not status.installed then "Not installed"
			elseif not status[key .. "_up"] then "Not connected" elseif not secure(auth) then "Set up sign-in first" else "Private network"
		table.insert(items, card(tile(if private then "network" else "globe", i+1), net[2], hint,
			usable and { network = key }, on == true, usable))
	end
	local current = s.confirm and s.results[s.confirm]
	local off = current and (current.mode == "serve" or current.mode == "funnel")
	return ui.column { style = { gap = 12 },
		group("Connections", link("Refresh", "refresh")), grid(items, width),
		if current then ui.row { align = "center", gap = "small",
			text((if off then "Disable " else "Allow private access through ") .. s.confirm .. "?", 14, ink, nil, true),
			ui.spacer(), button("Cancel", "close"), button(if off then "Disable" else "Enable", "apply", true) }
		else ui.row { align = "center", justify = "center",
			web(m, if secure(auth) then "Manage tunnels" else "Set up sign-in for remote access",
				if secure(auth) then "/settings/remote-access" else "/settings/security") },
	}
end

local function available(value: any): boolean
	return value == true or (type(value) == "number" and value > 0)
end

local function memory_review(s: any, width: number): any
	local review, page = s.review, memory_page(s.review)
	local rows, filters = {}, {}
	for _, name in page.categories do
		local active = name == review.filter
		table.insert(filters, ui.row { msg = { memoryFilter = name }, class = "setup-action",
			align = "center", style = { padding = { 8, 10 }, gap = 5, radius = 10,
				background = if active then "setup-selected" else panel, border = true, border_color = if active then orange else edge },
			text(name, 14, if active then orange else ink, "medium"), text(tostring(page.counts[name]), 13, dim) })
	end
	for _, i in page.visible do
		local idea = review.ideas[i]
		local source = if idea.title == idea.text then "" else idea.title
		if idea.mentions > 1 then source ..= (if source == "" then "" else " · ") .. tostring(idea.mentions) .. " mentions" end
		table.insert(rows, ui.column { style = { gap = 5 },
			ui.row { msg = { idea = i }, class = "setup-action", align = "center", style = { gap = 10 },
				icon(if idea.approved then "circle-check" else "circle", if idea.approved then orange else dim),
				text(idea.category, 14, ink, "semibold"), text(source, 13, dim) },
			ui.input { id = "idea-" .. idea.id, value = idea.text, change = "edit:" .. tostring(i),
				style = { background = panel, color = ink, padding = { 9, 12 }, border = true, border_color = edge, radius = 9, font_size = 15 } },
		})
	end
	local selected = tostring(page.counts.Selected)
	return ui.column { grow = true, align = "center", gap = "none",
		ui.row { height = 36, drag = true, shrink = false },
		ui.column { grow = true, scroll = true, width = width, key = review.filter .. tostring(page.current), style = { gap = 14 },
			text("Review suggested memories", 26, ink, "semibold", true),
			text(s.histories[s.source] or "", 14, dim, nil, true),
			text("Select details to remember or edit the text. Saved text may go to your embedding provider.", 14, dim, nil, true),
			review.limited and text("First 64 suggestions. Choose fewer chats to see more.", 13, dim),
			ui.row { wrap = true, gap = "small", table.unpack(filters) },
			group(selected .. " of " .. tostring(#review.ideas) .. " selected",
				#rows > 0 and link(if page.checked then "Clear page" else "Select page", "toggle-page")),
			if #rows > 0 then ui.column { style = { gap = 13 }, table.unpack(rows) }
			else link("No selection yet. Show all memories", { memoryFilter = "All" }),
		},
		ui.column { width = width, shrink = false, style = { gap = 12, padding = { 14, 0 }, border = "top", border_color = edge },
			s.error and text(s.error, 14, "setup-error", nil, true),
			page.pages > 1 and ui.row { align = "center",
				button("Previous", page.current > 1 and "previous-ideas"), ui.spacer(),
				text("Page " .. tostring(page.current) .. " of " .. tostring(page.pages), 14, dim),
				ui.spacer(), button("Next", page.current < page.pages and "next-ideas") },
			ui.row { wrap = true, gap = "small", button("Skip remaining", not busy(s) and "skip-ideas"), ui.spacer(),
				button(if busy(s) then "Saving…" else "Save selected (" .. selected .. ")", not busy(s) and page.canSave and "save-ideas", true) },
		},
	}
end

local function chat_review(s: any, count: number): any
	local review, rows = s.review, {}
	local choosing = review.range == "chosen"
	if choosing then
		for i, chat in review.chats do
			local sub = tostring(chat.messages) .. " messages" .. (if chat.existing then " · Already imported" else "")
			table.insert(rows, card(nil, chat.title, sub, { chat = i }, review.picked[chat.key] ~= nil))
		end
	end
	return ui.column { style = { gap = 10 },
		group("Conversation history · " .. tostring(count) .. " found", nil),
		ui.row { wrap = true, gap = "small",
			button("All chats", { range = "all" }, review.range == "all"),
			button("Last 30 days", { range = "recent" }, review.range == "recent"),
			button("Choose chats", { range = "chosen" }, choosing) },
		review.range == "recent" and text("Chats without dates are skipped.", 13, dim),
		choosing and ui.column { style = { gap = 6 },
			ui.column { style = { gap = 6 }, table.unpack(rows) },
			if s.pending.preview then text("Looking for chats…", 14, dim)
			elseif s.failed.preview then text(s.failed.preview, 14, "setup-error", nil, true)
			elseif review.after then link("Show more chats", "more-chats") else nil,
			review.unavailable > 0 and text(tostring(review.unavailable) .. " empty or unreadable", 13, dim),
			link("Refresh preview", { range = "chosen" }),
		},
		card(tile("book-open", 4), "Suggest memories from my messages", "Review and edit after import. Only approved details are saved.", "learn", review.suggest, true),
		ui.row { ui.spacer(), button("Import conversations", not busy(s) and (not choosing or next(review.picked)) and "history", true) },
	}
end

local function import_page(s: any, width: number): any
	local tabs, items = {}, {}
	local data = s.results[s.source] or {}
	local archive = nil
	for _, item in (s.results.history or {}).sources or {} do
		if item.source == s.source then archive = item end
	end
	for _, source in sources do
		if s.results.flags[source[1] .. "_detected"] then
			table.insert(tabs, button(source[2], { source = source[1] }, s.source == source[1]))
		end
	end
	for i, field in imports do
		if available(data[field[3]]) or (field[4] and available(data[field[4]])) then
			table.insert(items, card(tile("folder", i), field[2], nil, { field = field[1] }, s.selected[field[1]] == true))
		end
	end
	return ui.column { style = { gap = 14 },
		ui.row { wrap = true, justify = "center", gap = "small", table.unpack(tabs) },
		archive and ui.column { style = { gap = 10 },
			s.histories[s.source] and text(s.histories[s.source], 14, ink, nil, true),
			if archive.count then chat_review(s, archive.count) else text("Could not read conversation history.", 14, "setup-error") },
		if s.imported[s.source] then text(tostring(s.imported[s.source]) .. " imported", 15, colors[5][1])
		elseif s.pending[s.source] then text("Looking for settings…", 14, dim)
		elseif #items == 0 then text(s.failed[s.source] or (if archive then "No other settings found." else "Nothing available to import."), 14, dim, nil, true)
		else ui.column { style = { gap = 12 }, grid(items, width),
			ui.row { ui.spacer(), button("Import selected", next(s.selected) and "import", true) } },
	}
end

local function summary(s: any, m: any, width: number): any
	local model = selected_model(s, m)
	local provider = if model then model.provider else "Add a provider"
	for _, p in provider_list(s) do
		if model and (p.name or p.id) == model.provider then provider = provider_name(p) end
	end
	local enabled = 0
	for _, c in (s.results.skills or {}).categories or {} do
		if c.enabled then enabled += 1 end
	end
	local active = {}
	local checking, unknown = false, false
	for _, n in networks do
		if s.pending[n[1]] then checking = true end
		if s.failed[n[1]] then unknown = true end
		local status = s.results[n[1]] or {}
		if status.enabled or status.mode == "serve" or status.mode == "funnel" then table.insert(active, n[2]) end
	end
	local imported = {}
	for _, source in sources do
		if s.imported[source[1]] or s.histories[source[1]] then table.insert(imported, source[2]) end
	end
	local modes = {}
	for _, kind in { "stt", "tts" } do
		for _, p in (s.results.voice or {})[kind] or {} do
			if p.available and p.enabled then
				table.insert(modes, if kind == "stt" then "Voice input" else "Spoken replies")
				break
			end
		end
	end
	local names = channel_names(s)
	local auth = s.results.security or {}
	local items = {}
	local function cell(key: string, label: string, value: string, image: any)
		if not table.find(s.steps, key) then return end
		table.insert(items, ui.row { class = "setup-review", align = "center", height = 74,
			style = { gap = 13, padding = { 0, 14 }, radius = 10 }, msg = { jump = key }, accessibility_label = "Edit " .. label,
			image, ui.column { grow = true, style = { gap = 4 },
				text(label, 13, dim), text(if s.failed[key] then "Check settings" else value, 15, ink, "semibold") },
			icon("chevron-right", "setup-disabled") })
	end
	local theme = trim(s.draft.theme)
	cell("identity", "Assistant", trim(s.draft.agent) .. (if theme == "" then "" else " · " .. theme), tile("sparkles", 1))
	cell("llm", "AI provider", provider, if model and logos[model.provider] then art(logos[model.provider], 38) else tile("layers", 3))
	cell("voice", "Voice", if #modes == 0 then "Off" else table.concat(modes, " + "), tile("audio-lines", 2))
	cell("skills", "Skills", tostring(enabled) .. (if enabled == 1 then " category enabled" else " categories enabled"), tile("code", 3))
	cell("remote", "Remote access", if checking then "Checking…" elseif #active > 0 then table.concat(active, ", ")
		elseif unknown then "Check connections" else "Local only", tile("laptop", 5))
	cell("channel", "Channels", if #names == 0 then "Desktop only" else table.concat(names, ", "), tile("messages-square", 2))
	cell("import", "Imported from", if #imported == 0 then "Skipped" else table.concat(imported, ", "), tile("book-open", 4))
	cell("security", "Security", if auth.has_passkeys then "Passkey" elseif auth.has_password then "Password" else "Not configured", tile("shield-check", 5))
	local rows = {}
	local columns = if width >= 580 then 2 else 1
	for i = 1, #items, columns do
		table.insert(rows, ui.row { align = "center", gap = "none", shrink = false,
			style = { border = if i > 1 then "top" else nil, border_color = "setup-divider" },
			ui.column { width = if items[i+1] then (width - 20) / columns else width - 20, items[i] },
			columns == 2 and items[i+1] and ui.row { height = 42, width = 1, style = { background = edge } },
			columns == 2 and items[i+1] and ui.column { grow = true, items[i+1] },
		})
	end
	return ui.column { style = { gap = 16 },
		ui.column { style = { gradient = { angle = 180, from = "setup-review-top", to = "setup-review-bottom" }, radius = 18, border = true,
			border_color = edge, padding = { 2, 9 }, gap = 0 }, table.unpack(rows) },
		ui.row { align = "center", justify = "center", gap = "small", icon("notebook", dim),
			text("Edit any choice here or revisit it later in Settings.", 14, dim, nil, true) },
	}
end

local function sidebar(s: any, w: number, h: number, mac: boolean, dark: boolean): any
	local steps = {}
	local compact = w < 160
	local row = math.clamp(math.floor((h - 230) / #s.steps), 42, 56)
	for i, key in s.steps do
		local current = key == s.step
		local past = i < s.reached
		local active = not current and i <= s.reached and not busy(s) and not s.editor
		table.insert(steps, ui.row {
			class = if active then "setup-review" else nil, accessibility_label = pages[key][1],
			height = row - 3, align = "center", shrink = false, justify = if compact then "center" else "start",
			msg = active and { jump = key }, style = { padding = { 0, if compact then 0 else 14 }, gap = 14,
				background = if current then "setup-current" else nil, radius = 10,
				border = current, border_color = "setup-current-border" },
			ui.row { width = 28, height = 28, align = "center", justify = "center", shrink = false,
				style = { radius = 14, border = true, border_color = if current then "setup-fill" elseif past then "setup-completed-border" else "setup-step-border",
					background = if current then "setup-fill" elseif past then "setup-completed" else "setup-rail" },
				if past and not current then icon("check", orange) else text(tostring(i), 13, if current then "#211611" else dim, "semibold") },
			not compact and text(pages[key][1], 15, if current then orange elseif past then ink else dim, "semibold"),
			current and not compact and ui.spacer(),
			current and not compact and ui.row { width = 6, height = 6, style = { background = orange, radius = 3 } },
		})
	end
	local bottom = if compact then 8 else math.clamp(h - row * #s.steps - 134, 48, math.floor(w * 0.75))
	return ui.column { width = w, gap = "none", shrink = false, style = { background = "setup-rail", border = "right", border_color = edge },
		ui.row { height = if h < 755 then 104 else 134, drag = true, align = "center", justify = if compact then "center" else "start",
			style = { padding = { 36, if compact then 0 else 32, 0,  if compact then 0 else 32 }, gap = 10 },
			art("mascot-v2", 44), not compact and text("Moltis", 23, ink, "semibold") },
		ui.column { grow = true, scroll = true, style = { padding = { 0, if compact then 8 else 19 }, gap = 3 }, table.unpack(steps) },
		ui.column { height = bottom, gap = "none", justify = "end", shrink = false,
			not compact and ui.image { src = if dark then "art/landscape.png" else "art/landscape-light.png", width = w-1, height = bottom, fit = "fill" },
			not compact and ui.row { float = { bottom = 20, left = 30 }, align = "center", gap = "small",
				ui.row { width = 7, height = 7, style = { background = "#77e6b4", radius = 4 } },
				text(if mac then "Running on this Mac" else "Running locally", 13, "#ffffff", "medium") },
		},
	}
end

local function body(s: any, m: any, width: number): any
	local key = s.step
	if s.pending[key] and not s.results[key] then
		return ui.row { justify = "center", ui.icon { name = "loader-circle", spin = true, style = { color = orange } } }
	end
	if s.failed[key] and key ~= "identity" then
		return ui.column { align = "center", text(s.failed[key], 14, "setup-error", nil, true),
			button("Try again", if key == "security" then "refresh" else "retry") }
	end
	if key == "llm" then return providers(s, m, width)
	elseif key == "voice" then return voice(s, width)
	elseif key == "skills" then return skills(s, width)
	elseif key == "identity" then return identity(s, width)
	elseif key == "channel" then return channel(s, width)
	elseif key == "remote" then return remote(s, m, width)
	elseif key == "import" then return import_page(s, width)
	elseif key == "security" then return security(s, m)
	else return summary(s, m, width) end
end

local function view(s: any, app: any)
	local m, window = app.moltis or {}, app.window or {}
	local w, h = window.width or 1080, window.height or 720
	local rail = if w < 824 then 76 else math.clamp(math.floor(w * 0.25), 216, 296)
	local main = math.max(240, w - rail)
	if not s.discovered then
		return ui.column { grow = true, style = { background = bg }, justify = "center", align = "center",
			art("mascot-v2", 72), text("Preparing setup…", 16, dim) }
	end
	local review = s.step == "summary"
	local width = math.min(main - 54, if review then 732 else 660)
	if s.step == "import" and #s.review.ideas > 0 then
		return ui.row { grow = true, gap = "none", style = { background = bg },
			sidebar(s, rail, h, window.platform == "macos", app.dark), memory_review(s, width) }
	end
	local index = table.find(s.steps, s.step) or 1
	local page = pages[s.step]
	local model = selected_model(s, m)
	local title, subtitle = page[2], page[3]
	if review then
		title = if model then "You’re all set, " .. trim(s.draft.owner) else "Almost there, " .. trim(s.draft.owner)
		subtitle = if model then trim(s.draft.agent) .. " is ready for your first chat."
			else "Choose an AI provider below or add one in Settings when you’re ready to chat."
	end
	local header = math.floor(math.min(main * 0.2375, h * 0.25, 228))
	local panorama = math.floor(math.min(main * 0.281, h * 0.31, 288))
	local mascot = math.floor(panorama * 0.52)
	local allow = not busy(s) and s.discovered and not (s.results.security or {}).setup_required
		and (s.step ~= "identity" or ready(s)) and not s.keyFor and not s.confirm
	local skip = not s.reviewing and not review and s.step ~= "identity" and not (s.results.security or {}).setup_required
	local label = if s.saving then "Saving…" elseif s.editor then "Done" elseif s.reviewing then "Back to summary"
		elseif review then (if model then "Start chatting" else "Finish setup") else "Continue"
	local nextMsg: any = if s.editor then "done" elseif review then { msg = "finish", model = model and model.id } else "next"
	local footer = math.min(main - 48, 796)
	return ui.row { grow = true, gap = "none", style = { background = bg },
		sidebar(s, rail, h, window.platform == "macos", app.dark),
		ui.column { grow = true, gap = "none",
			if s.editor then ui.column { grow = true, style = { background = "background" },
				ui.row { height = 32, drag = true }, ui.mount(s.editor) }
			else ui.column { key = s.step, grow = true, scroll = true, align = "center", gap = "none",
				ui.row { height = if review then panorama else header, width = main, drag = true, shrink = false, justify = "center",
					if review then ui.image { src = if app.dark then "art/summary.png" else "art/summary-light.png", width = main, height = panorama, fit = "fill" } else art(s.step, main, header),
					review and ui.row { float = { top = math.floor(panorama * 0.18), left = math.floor((main-mascot)/2) }, art("mascot-v2", mascot) } },
				ui.column { width = width, shrink = false, align = "center", style = { gap = 8, padding = { 4, 0, 24, 0 } },
					not review and text("S T E P   " .. tostring(index) .. "   O F   " .. tostring(#s.steps), 11, orange, "semibold"),
					text(title, if width < 526 then 24 elseif review then 35 else 31, ink, "semibold"),
					text(subtitle, 15, dim, nil, true) },
				ui.column { width = width, shrink = false, style = { padding = { 0, 0, 18, 0 } }, body(s, m, width) },
			},
			ui.column { align = "center", shrink = false,
				s.error and ui.column { width = footer, text(s.error, 14, "setup-error", nil, true) },
				ui.row { width = footer, height = if h < 680 then 66 else 84, align = "center",
					style = { border = "top", border_color = edge, gap = 19 },
					not s.editor and not s.reviewing and index > 1 and button("Back", not busy(s) and "back", false, "back"),
					ui.spacer(),
					skip and not s.editor and main > 455 and ui.row { class = "setup-action", msg = allow and "next",
						text("Skip for now", 14, dim, "medium") },
					button(label, (allow or s.editor) and nextMsg, true, if not s.editor then "next" else nil),
				},
			},
		},
	}
end

return mod {
	title = "Set up Moltis",
	subscribe = { "provider/moltis" },
	init = initial,
	update = update,
	view = view,
}
