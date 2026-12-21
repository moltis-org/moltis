-- Run with preview.sh --test in the actual Moonframe runtime.
local function testTheme()
	local state = initial()
	local function background(windowDark, systemDark)
		local tree = view(state, {
			dark = windowDark,
			appearance = { system_dark = systemDark },
			window = { width = 1160, height = 820 },
		})
		return tree.style.background
	end

	assert(background(true, nil) == dark.bg, "A fresh preview should follow a dark host")
	assert(background(false, nil) == light.bg)
	assert(background(false, true) == dark.bg)
	assert(background(true, false) == light.bg)
	update(state, { set = "Theme", choice = "Light" })
	assert(background(true, true) == light.bg)
	update(state, { set = "Theme", choice = "Dark" })
	assert(background(false, false) == dark.bg)
	update(state, { set = "Theme", choice = "System" })
	assert(background(false, true) == dark.bg)
	assert(background(true, false) == light.bg)
end

local function testRoutes()
	assert(#screens==52)
	local state = initial()
	for i,screen in screens do
		update(state,{go=i})
		assert(activeId(state)==i)
		assert(#search(screen.title)>0)
		if i~=#screens then
			local body = pageView(state,light,screen,{width=1160,height=820})
			assert(body[1]~=nil,"No content for "..screen.title)
			assert(state.last[screen.parent.name]==i)
		end
	end
	update(state,"back")
	assert(not state.full)
	update(state,{field="nav",value="Whisper"})
	update(state,"first")
	assert(screens[state.current].name=="Speech to text")
	update(state,"next")
	update(state,{page="Nodes"})
	update(state,{page="Voice"})
	assert(screens[state.current].name=="Text to speech")
	update(state,"approve")
	update(state,"note")
	update(state,{input=1,value="Voice feedback"})
	update(state,"save")
	assert(state.notes[tostring(state.current)]=="Voice feedback" and state.approved[tostring(state.current)])
	assert(not initial().notes[tostring(state.current)])
end

local function testData()
	local state = initial()
	local count=#state.data.Computers
	update(state,{remove="Pairing",index=1,into="Computers"})
	assert(#state.data.Computers==count+1 and #state.data.Pairing==0)
	update(state,{remove="Computers",index=1})
	assert(#state.data.Computers==count and #initial().data.Pairing==1)
	update(state,{edit="Projects",index=1})
	update(state,{input=1,value="Unsaved"})
	update(state,"close")
	assert(state.data.Projects[1][1]=="Moltis")
	update(state,{edit="Projects",index=1})
	update(state,{input=1,value="Edited"})
	update(state,"save")
	assert(state.data.Projects[1][1]=="Edited")
	update(state,"prune")
	assert(#state.data.Images==2)
end

local function testEditor()
	local state=initial()
	assert(matches(state.draft,"[server]") and matches(state.draft,"[env]"))
	assert(#string.split(state.draft,"\n")>900)
	update(state,{field="find",value="[voice.tts]"})
	update(state,"seek")
	assert(state.line>600)
	local draft=state.draft.."\n# Local change"
	update(state,{field="draft",value=draft})
	assert(matches(editorDiff(state),"+ # Local change"))
	update(state,"save-config")
	update(state,"restore")
	assert(state.draft==template)
	update(state,"revert")
	assert(state.draft==draft)
end

local function testTail()
	local state=initial()
	update(state,{set="level",choice="WARN"})
	update(state,{field="filter",value="OLLAMA"})
	update(state,{at_end=false})
	local position=state.jump
	appendLog(state,{"INFO","ollama","Hidden"})
	appendLog(state,{"WARN","other","Hidden"})
	assert(state.pending==0)
	appendLog(state,{"WARN","ollama","Visible"})
	assert(state.pending==1 and state.paused and state.jump==position)
	update(state,"expand")
	assert(state.full and state.paused)
	update(state,"live")
	assert(not state.paused and state.pending==0)
	position=state.jump
	appendLog(state,{"WARN","other","Hidden"})
	assert(state.jump==position)
	appendLog(state,{"WARN","ollama","Following"})
	assert(state.jump==position+1)
	update(state,"hide")
	update(state,{test="OpenAI"})
	assert(state.drawer and matches(state.logs[#state.logs][3],"OpenAI"))
	for _=1,320 do update(state,{topic="provider/pulse"}) end
	assert(#state.logs==300)
end
testTheme()
testRoutes()
testData()
testEditor()
testTail()
