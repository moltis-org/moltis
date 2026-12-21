local function sidebar(s,c)
	local items = {}
	if s.nav~="" then
		for _,hit in search(s.nav) do
			table.insert(items,ui.row{class="hit",height=32,msg={go=hit.id},align="center",
				style={radius=6,padding={0,6}},text(hit.title,c.ink,12)})
		end
		if #items==0 then table.insert(items,text("No matching settings",c.mute,13)) end
	else
		local group = ""
		for _,p in pages do
			if group~=p.group then
				group=p.group
				table.insert(items,ui.row{height=26,align="end",style={padding={0,9,4,9}},text(group,c.mute,11.5,"semibold")})
			end
			local on = screens[s.current].parent == p
			table.insert(items,ui.row{msg={page=p.name},class=if on then nil else "hit",align="center",
				height=27,style={gap=10,padding={0,10},radius=7,background=if on then "#176fec" else nil},
				glyph(p.icon,if on then "#ffffff" else c.mute),text(p.name,if on then "#ffffff" else c.ink,13,"medium")})
		end
	end
	return ui.column{width=232,shrink=false,gap="none",style={padding={0,12},background=c.side,border="right",border_color=c.line},
		ui.row{height=54,drag=true,shrink=false},
		ui.row{height=34,align="center",shrink=false,style={gap=5,background=c.pale,padding={0,8},radius=8,border=true,border_color=c.line},
			glyph("search",c.mute),field(c,"nav",s.nav,"Search settings",{field="nav"},{submit="first",focus=s.focus=="nav",
				style={background=c.pale,border=false,color=c.ink,padding=0}}),text("⌘F",c.mute,12)},
		ui.column{scroll=true,grow=true,gap="none",scrollbar=false,table.unpack(items)},
		ui.row{height=43,shrink=false,align="center",style={padding={0,7},gap=8,border="top",border_color=c.line},
			text("🦀",c.ink,21),text("Local gateway",c.ink,13,"medium"),space(),dot("#24b578")},
	}
end

local function tabs(s,c,p)
	local parts = {}
	local segmented = #p.tabs<4
	for _,screen in p.tabs do
		local active = s.current==screen.id
		local ink = if active then c.ink else c.mute
		local style = {padding={0,13},gap=7}
		if segmented then
			style.radius=7
			if active then style.background=c.card; style.shadow="0 1px 3px #1a23302b" end
		elseif active then style.border="bottom"; style.border_color="#176fec" end
		local data = s.data[destination(screen)]
		table.insert(parts,ui.row{align="center",msg={go=screen.id},height=if segmented then 32 else 40,
			class=if active then nil else "hit",style=style,
			text(screen.name,ink,if segmented then 13 else 14,if active then "semibold" else "medium"),
			data and ui.row{style={radius=10,padding={1,6},background=if active then c.tint else c.pale},
				text(#data,if active then c.blue else c.mute,11.5,"medium")}})
	end
	return ui.row{hug=segmented,shrink=false,scroll=if segmented then nil else "x",scrollbar=false,
		style=if segmented then {padding=3,gap=2,radius=10,background=c.pale} else {border="bottom",border_color=c.line,gap=7},
		table.unpack(parts)}
end

local function view(s,app)
	local theme = s.values.Theme
	local systemDark = app.appearance.system_dark
	if systemDark == nil then systemDark = app.dark end
	local c = if theme == "Dark" or (theme == "System" and systemDark) then dark else light
	local screen = screens[s.current]
	local p = screen.parent
	local content,action = pageView(s,c,screen,app.window)
	local windowWidth = app.window.width or 1160
	local raw = screen.name=="moltis.toml"
	local body = ui.column{grow=true,scroll=not raw,key="page-"..s.current,align="center",style={padding={24,32}},
		ui.column{grow=raw,width=math.max(280,math.min((windowWidth-296),if raw then 1600 else 790)),style={gap=19},
			ui.row{height=36,align="center",shrink=false,text(p.name,c.ink,25,"bold"),space(),action},
			#p.tabs>1 and tabs(s,c,p),
			content,
		},
	}
	local show = if raw then s.configDrawer else s.drawer
	local main = if s.full then consoleView(s) elseif show then ui.vsplit {
		id="console-split",resize={resize=true},divider=false,
		ui.pane{min=180,body},ui.pane{size=s.panel,min=126,fixed=true,consoleView(s)},
	} else body
	local bar = if s.full then dark else c
	local key = tostring(activeId(s))
	return ui.row{grow=true,gap="none",style={background=c.bg},
		not s.full and sidebar(s,c),
		ui.column{grow=true,gap="none",
			ui.row{height=56,shrink=false,align="center",drag=true,
				style={background=bar.bg,padding={0,18,0,if s.full then 82 else 18},gap=6,border="bottom",border_color=bar.line},
				tool(bar,"chevron-left","Back","back"),text("Settings",bar.ink,15,"semibold"),
				space(),s.full and text("🦀  Moltis Console",bar.ink,15,"semibold"),s.full and space(),
				s.notice and text(s.notice,bar.mute,12),
				tool(bar,"chevron-left","Previous screen","prev"),
				ui.row{msg="summary",class="hit",tooltip="Review all screens",text(`{activeId(s)} / {#screens}`,bar.mute,12)},
				tool(bar,"chevron-right","Next screen","next"),
				tool(bar,"message-square","Review note","note"),
				tool(bar,if s.approved[key] then "circle-check" else "circle","Approve this screen","approve"),
				not s.full and ui.row{class="hit",msg="drawer",align="center",style={padding={6,8},gap=8,radius=6},
					glyph("terminal",bar.ink),text(if show then "Hide console" else "Console",bar.ink,13,"medium")},
			},
			main,
		},
		dialog(s,c),
	}
end

local definition = {
	title="Moltis Settings · Preview",
	subscribe={"provider/pulse"},
	keys={["secondary-f"]="search",["alt-right"]="next",["alt-left"]="prev",["secondary-s"]="save-config"},
	init=initial,update=update,view=view,
}
