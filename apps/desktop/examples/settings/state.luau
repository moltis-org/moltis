local levels = {"All levels","ERROR","WARN","INFO","DEBUG","TRACE"}
local function visibleLine(s, entry)
	return (s.level == levels[1] or s.level == entry[1])
		and matches(entry[2] .. " " .. entry[3], s.filter)
end

local function appendLog(s, sample)
	s.sequence += 1
	local time = (20 * 3600 + 21 * 60 + s.sequence * 2) % 86400
	local stamp = string.format("%02d:%02d:%02d.%03d", math.floor(time/3600), math.floor(time/60)%60, time%60, (s.sequence*157)%1000)
	local entry = {sample[1],sample[2],sample[3],stamp}
	table.insert(s.logs, entry)
	if #s.logs > 300 then table.remove(s.logs, 1) end
	if visibleLine(s,entry) then
		if s.paused then s.pending += 1 else s.jump += 1 end
	end
end

local function initial()
	local config = "# Moltis · Sample overrides\n# Uncomment only the settings you want to override.\n\n" .. string.sub(template, (string.find(template, "[server]", 1, true)))
	config = string.gsub(config, "# terminal_enabled = true", "terminal_enabled = true")
	config = string.gsub(config, "# %[identity%]\n# name = \"moltis\"", "[identity]\nname = \"Moltis\"")
	local s = {
		current = byName.Nodes.tabs[1].id, drawer = true, full = false, panel = 206,
		nav = "", history = {}, last = {}, query = "", data = fixtures(), values = { Theme = "System" }, approved = {}, notes = {},
		sequence = 0, pending = 0, logs = {}, level = levels[1], filter = "", paused = false, jump = 1,
		saved = config, draft = config, find = "", line = 1, file = "SOUL.md",
		files = {
			["SOUL.md"] = "# Identity\n\nYou are Moltis, a thoughtful assistant.\nKeep answers concise and specific.",
			["AGENTS.md"] = "# Workspace\n\nRun focused tests before handing off changes.",
			["MEMORY.md"] = "# Memory\n\nWeekly planning happens on Monday.",
		},
	}
	s.data.Profile = {{"Moltis","Alex","🦀"}}
	for _ = 1, 4 do
		for _, sample in samples do appendLog(s,sample) end
	end
	return s
end

local function activeId(s)
	return if s.full then #screens else s.current
end

local function navigate(s, id, back)
	if not screens[id] then return end
	if id ~= s.current and not back and id ~= #screens then table.insert(s.history,s.current) end
	s.full = id == #screens
	if not s.full then
		s.current = id
		s.last[screens[id].parent.name] = id
	end
	s.query, s.nav, s.modal, s.focus, s.notice = "", "", nil, nil, nil
end

local function follow(s)
	s.paused, s.pending, s.jump = false, 0, s.jump + 1
end

local function activity(s, text)
	s.notice = text
	appendLog(s, {"INFO","settings",text})
end

local function saveForm(s)
	local dialog = s.modal
	if dialog.note then
		s.notes[tostring(activeId(s))] = dialog.values[1]
	elseif dialog.kind then
		local list = s.data[dialog.kind]
		if dialog.values[1] == "" then return end
		if dialog.index then list[dialog.index] = dialog.values else table.insert(list,dialog.values) end
		activity(s, dialog.title .. " · saved in preview")
	end
	s.modal = nil
end

local function findLine(s, reverse)
	local hits = {}
	for i, line in string.split(s.draft,"\n") do
		if s.find ~= "" and matches(line,s.find) then table.insert(hits,i) end
	end
	if #hits == 0 then s.notice = "No matches"; return end
	local idx = table.find(hits,s.line)
	local nextHit = if idx then ((idx-1+(if reverse then -1 else 1)) % #hits)+1 else 1
	s.line = hits[nextHit]
	s.notice = string.format("%d of %d",nextHit,#hits)
end

local function update(s,m)
	if type(m) == "table" and m.topic then
		local show = if screens[s.current].name=="moltis.toml" then s.configDrawer else s.drawer
		if m.topic == "provider/pulse" and (s.full or show) then
			appendLog(s,samples[s.sequence % #samples+1])
		end
		return s
	end
	if type(m) == "string" then
		if m == "back" then
			if s.full then s.full = false else navigate(s,table.remove(s.history),true) end
		elseif m == "next" then navigate(s,activeId(s)+1)
		elseif m == "prev" then navigate(s,activeId(s)-1)
		elseif m == "drawer" then
			if screens[s.current].name=="moltis.toml" then s.configDrawer=not s.configDrawer else s.drawer=not s.drawer end
		elseif m == "expand" then s.full = not s.full; s.drawer = true; s.configDrawer=true
		elseif m == "hide" then s.full = false; s.drawer = false; s.configDrawer=false
		elseif m == "pause" then s.paused = true
		elseif m == "live" then follow(s)
		elseif m == "search" then s.focus = if s.full then "filter" elseif screens[s.current].name == "moltis.toml" then "find" else "nav"
		elseif m == "first" then
			local first = search(s.nav)[1]
			if first then navigate(s,first.id) end
		elseif m == "approve" then
			local key = tostring(activeId(s))
			s.approved[key] = not s.approved[key]
		elseif m == "note" then
			s.modal = { note=true, title=screens[activeId(s)].title, values={s.notes[tostring(activeId(s))] or ""} }
		elseif m == "summary" or m == "sections" or m == "diff" or m == "reset" then s.modal = {mode=m}
		elseif m == "close" then s.modal, s.notice, s.focus = nil, nil, nil
		elseif m == "save" and s.modal then saveForm(s)
		elseif m == "save-config" then s.saved = s.draft; s.modal = nil; activity(s,"Saved in preview")
		elseif m == "revert" then s.draft = s.saved; s.line = 1
		elseif m == "restore" then s.modal = nil; s.draft = template; s.line = 1
		elseif m == "seek" or m == "reverse" then findLine(s,m=="reverse")
		elseif m == "prune" then
			s.modal = nil
			for i=#s.data.Images,1,-1 do if s.data.Images[i][3]=="Unused" then table.remove(s.data.Images,i) end end
		elseif m == "remove-all" then s.data.Containers = {}; s.modal = nil
		end
		return s
	end
	if type(m) ~= "table" then return s end
	if m.go then navigate(s,m.go)
	elseif m.page then navigate(s,s.last[m.page] or byName[m.page].tabs[1].id)
	elseif m.sizes then s.panel = m.sizes[2] or s.panel
	elseif m.at_end == false then s.paused = true
	elseif m.field then
		s[m.field] = m.value or ""
		if m.field == "filter" then follow(s) end
		if m.field == "find" then s.notice = nil end
	elseif m.workspace then s.files[s.file] = m.value
	elseif m.file then s.file = m.file
	elseif m.line then s.line = m.line; s.modal = nil
	elseif m.edit then
		local row = s.data[m.edit][m.index] or {}
		local values = {}
		for i,_ in fields[m.edit] do values[i] = row[i] or (m.defaults or {})[i] or "" end
		s.modal = {title=m.title or row[1] or m.edit,kind=m.edit,index=m.index,values=values}
	elseif m.input and s.modal then s.modal.values[m.input] = m.value
	elseif m.dialog then s.modal = m.dialog
	elseif m.choose then s.modal = {title=m.choose, choices=m.options, key=m.key}
	elseif m.set then
		if m.set == "level" then s.level = m.choice; follow(s)
		else s.values[m.set] = m.choice end
		s.modal = nil
	elseif m.toggle then s.values[m.toggle] = not m.current
	elseif m.remove then
		local item = table.remove(s.data[m.remove],m.index)
		if item and m.into then table.insert(s.data[m.into],item) end
		s.modal = nil
	elseif m.add then
		table.insert(s.data[m.add],m.row)
		s.modal = nil
		activity(s,m.row[1] .. " added")
	elseif m.test then
		s.drawer = true
		appendLog(s,{"DEBUG","providers","Testing " .. m.test})
		appendLog(s,{"INFO","providers",m.test .. " connection successful · 204 ms"})
	elseif m.action then activity(s,m.action); s.modal = nil
	end
	return s
end
