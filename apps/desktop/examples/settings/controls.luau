local light = {
	bg="#f9f9fb", side="#e9eef6", card="#ffffff", ink="#202531", mute="#687385", line="#dfe3eb",
	tint="#e8effb", blue="#1868ce", green="#168059", pale="#e9ebf1", red="#c63545",
}
local dark = {
	bg="#1d2129", side="#242a34", card="#272d37", ink="#eef2fb", mute="#a6b2c3", line="#3a424e",
	tint="#233b5e", blue="#88b8ff", green="#69d6aa", pale="#343d4e", red="#ff938b",
}
local function text(label, color, size, weight)
	return ui.text { tostring(label), style = { color=color, font_size=size or 14, weight=weight or "normal" }, truncate=true }
end
local function glyph(icon,color)
	return ui.icon { name=icon, style={color=color}, size="small" }
end
local function space()
	return ui.row { grow=true }
end
local function button(c,label,msg,icon,primary)
	local ink = if primary then "#ffffff" else c.ink
	return ui.row {
		class="action", msg=msg, align="center", justify="center", hug=true, shrink=false,
		style={padding={6,11},gap=6,radius=7,background=if primary then "#176fec" else c.card,
			border=not primary,border_color=c.line},
		icon and glyph(icon,ink), text(label,ink,13,"medium"),
	}
end
local function tool(c,icon,label,msg)
	return ui.row { class="hit",msg=msg,tooltip=label,accessibility_label=label,width=28,height=28,
		align="center",justify="center",style={radius=6},glyph(icon,c.mute) }
end
local function dot(color)
	return ui.row {width=7,height=7,shrink=false,style={background=color,radius=4}}
end
local function status(c,label,bad)
	local color = if bad then c.red else c.green
	return ui.row {align="center",style={gap=6},dot(color),text(label,color,12)}
end
local function field(c,id,value,placeholder,msg,extra)
	local props = { id=id,grow=true,value=value,placeholder=placeholder,change=msg,
		style={background=c.card,color=c.ink,border_color=c.line} }
	for key,v in extra or {} do props[key] = v end
	return ui.input(props)
end
local function toggle(s,c,key,default)
	local enabled = s.values[key]
	if enabled == nil then enabled = default ~= false end
	return ui.row { msg={toggle=key,current=enabled},accessibility_label=key, width=36,height=21,align="center",
		justify=if enabled then "end" else "start",style={background=if enabled then "#176fec" else "#9da8ba",radius=12,padding=2},
		ui.row{width=17,height=17,style={background="#ffffff",radius=9}} }
end
local function choice(s,c,key,options,default)
	return button(c,s.values[key] or default or options[1],{choose=key,key=key,options=options},"chevron-down")
end
local function card(c,rows)
	if #rows == 0 then table.insert(rows,ui.row{height=55,align="center",justify="center",text("No entries",c.mute,13)}) end
	local parts = {}
	for i,r in rows do
		if i>1 then table.insert(parts,ui.row{height=1,style={background=c.line}}) end
		table.insert(parts,r)
	end
	return ui.column { gap="none",shrink=false,style={background=c.card,border=true,border_color=c.line,radius=12,padding={0,15}},
		table.unpack(parts) }
end
local brand = {OpenAI="openai", Anthropic="anthropic", Ollama="ollama", ["Google Gemini"]="gemini", OpenRouter="openrouter", Telegram="telegram", Discord="discord", GitHub="github"}
local function row(c,title,desc,icon,...)
	return ui.row {
		shrink=false,align="center",height=if desc and desc~="" then 65 else 52,style={gap=12},
		icon and ui.row {width=36,height=36,align="center",justify="center",style={radius=9,background=if brand[title] then "#eef2f8" else c.tint},if brand[title] then ui.image{src=brand[title]..".svg",width=21,height=21} else glyph(icon,c.blue)},
		ui.column { grow=true,style={gap=2},text(title,c.ink,14,"medium"),desc and desc~="" and text(desc,c.mute,12.5) },
		...
	}
end
local function labelGroup(c,label,rows)
	return ui.column {shrink=false,style={gap=9},label and text(label,c.ink,14,"semibold"),card(c,rows)}
end
local function editorDiff(s)
	local before, after = string.split(s.saved,"\n"),string.split(s.draft,"\n")
	local first,old,new = 1,#before,#after
	while first<=old and before[first]==after[first] do first+=1 end
	while old>=first and new>=first and before[old]==after[new] do old-=1; new-=1 end
	local diff = {}
	for i=first,old do table.insert(diff,"- "..before[i]) end
	for i=first,new do table.insert(diff,"+ "..after[i]) end
	return if #diff==0 then "No changes since the last save." else table.concat(diff,"\n")
end
local function dialog(s,c)
	local d = s.modal
	if not d then return nil end
	local contents,footer = {},{}
	local title = d.title
	local function action(label,msg)
		table.insert(footer,button(c,label,msg,nil,true))
	end
	local function option(name,msg)
		table.insert(contents,ui.row{class="hit",align="center",height=35,msg=msg,style={radius=6,padding={0,7}},
			text(name,c.ink,13),space(),glyph("chevron-right",c.mute)})
	end
	if d.mode=="summary" then
		title = "Design review"
		local lines = {}
		for i,screen in screens do
			local key = tostring(i)
			local name = (if s.approved[key] then "✓  " else "○  ") .. screen.title
			option(name,{go=i})
			local note = s.notes[key] or ""
			if note~="" then table.insert(contents,text(note,c.mute,12)) end
			table.insert(lines,name .. "  " .. note)
		end
		table.insert(footer,ui.row{copy=table.concat(lines,"\n"),class="hit",text("Copy review",c.blue,13,"medium")})
	elseif d.mode=="sections" then
		title = "Jump to section"
		for i,line in string.split(s.draft,"\n") do
			local section = string.match(line,"^#?%s*%[%[?([%w_%.%-]+)%]")
			if section then option(section.."   ·   "..i,{line=i}) end
		end
	elseif d.mode=="diff" then
		title = "Review changes"
		table.insert(contents,ui.input{id="diff",mono=true,disabled=true,multiline=true,rows=14,value=editorDiff(s)})
		action("Save","save-config")
	elseif d.mode=="reset" then
		title = "Restore the documented template?"
		table.insert(contents,text("Replace the draft in this preview only.",c.mute))
		action("Restore","restore")
	elseif d.choices then
		for _,v in d.choices do option(v,{set=d.key,choice=v}) end
	elseif d.kind or d.note then
		for i,label in (if d.note then {"Review note"} else fields[d.kind]) do
			local multi = d.note or label=="Prompt" or label=="SOUL.md" or label=="Project context"
			table.insert(contents,text(label,c.ink,13,"medium"))
			table.insert(contents,field(c,"edit-"..i,d.values[i],label,{input=i},{
				focus=i==1,multiline=multi,rows=if multi then 4 else nil,keys={escape="close"},
			}))
		end
		table.insert(contents,text("Simulated only. Use fictional values.",c.mute,12))
		action("Save","save")
	else
		for _,v in d.lines or {} do table.insert(contents,text(v,c.ink,14)) end
		if d.confirm then action(d.confirm,d.submit) end
	end
	return ui.overlay {
		open=true,width=480,backdrop=true,dismiss="close",keys={escape="close"},
		content=ui.column {style={background=c.card,radius=15,padding=20,gap=15},
			ui.row{align="center",text(title,c.ink,18,"semibold"),space(),tool(c,"x","Close","close")},
			ui.column{scroll=true,max_height=380,style={gap=9},table.unpack(contents)},
			ui.row{align="center",gap="small",space(),button(c,"Close","close"),table.unpack(footer)},
		},
	}
end
