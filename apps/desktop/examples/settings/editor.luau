local function configView(s,c,window)
	local height = (window.height or 820) - (if s.configDrawer then s.panel else 0)
	local rows = math.max(4, math.floor((height-318)/20))
	local lines = #string.split(s.draft,"\n")
	local input = ui.input {
		id="toml",class="field-code",style=codeStyle,value=s.draft,multiline=true,code="toml",mono=true,rows=rows,
		line=s.line,change={field="draft"},keys={["secondary-s"]="save-config",["secondary-f"]="search"},
	}
	return ui.column{grow=true,style={gap=12},
		ui.column{gap="none",style={radius=11,clip=true,border=true,border_color=c.line,background=c.card},
			ui.row{height=46,align="center",style={gap=6,padding={0,10}},
				button(c,"Jump to section","sections","chevron-down"),space(),
				field(c,"find",s.find,"Find in file",{field="find"},{width=245,grow=false,focus=s.focus=="find",submit="seek"}),
				tool(c,"chevron-left","Previous match","reverse"),tool(c,"chevron-right","Next match","seek")},
			input,
			ui.row{height=35,align="center",style={padding={0,12}},
				status(c,if s.saved==s.draft then "Saved in preview" else "Unsaved changes",s.saved~=s.draft),space(),
				text(`{lines} lines     UTF-8     TOML`,c.mute,12)}
		},
		ui.row{align="center",style={gap=9},button(c,"Restore template","reset"),button(c,"Revert","revert"),space(),
			text("Preview only · Saves stay in memory",c.mute,12)},
	},ui.row{align="center",style={gap=8},button(c,"Review changes","diff"),button(c,"Save","save-config",nil,true)}
end

local function workspaceView(s,c)
	local options = {}
	for _,v in {"SOUL.md","AGENTS.md","MEMORY.md"} do
		table.insert(options,button(c,v,{file=v},nil,v==s.file))
	end
	return ui.column {style={gap=14},ui.row{gap="small",table.unpack(options)},
		ui.input{id="workspace",mono=true,value=s.files[s.file],multiline=true,rows=12,change={workspace=true}}},
		button(c,"Save changes",{action=s.file.." saved in preview"},nil,true)
end
