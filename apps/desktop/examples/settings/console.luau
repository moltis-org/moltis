local logColors = { INFO="#5ad6b2",WARN="#ffc66d",ERROR="#ff827f",DEBUG="#ac9cdb",TRACE="#ac9cdb" }
local function consoleView(s)
	local rows, plain = {}, {}
	for _,entry in s.logs do
		if visibleLine(s,entry) then
			local level,source,message,time = table.unpack(entry)
			local line = string.format("%s  %-5s  %-14s  %s",time,level,source,message)
			table.insert(plain,line)
			table.insert(rows, entry)
		end
	end
	return ui.column {grow=true,gap="none",style={background="#13171e",clip=true,padding={0,0,6,0}},
		ui.row {height=47,shrink=false,align="center",style={background="#20252f",padding={0,14},margin={0,0,6,0},gap=8},
			glyph("terminal",dark.ink),text("Logs",dark.ink,13,"semibold"),
			dot(if s.paused then "#f5bb68" else "#4ad9a3"),text(if s.paused then "Paused" else "Live",dark.ink,12),
			space(),
			ui.input{id="logs",class="filter",width=187,value=s.filter,placeholder="Filter logs",change={field="filter"},focus=s.focus=="filter"},
			button(dark,s.level,{choose="Filter level",key="level",options=levels},"chevron-down"),
			tool(dark,if s.paused then "play" else "pause","Toggle follow",if s.paused then "live" else "pause"),
			ui.row{class="hit",copy=table.concat(plain,"\n"),tooltip="Copy matching lines",glyph("copy",dark.mute)},
			tool(dark,if s.full then "minimize-2" else "maximize-2","Expand or dock","expand"),
			tool(dark,"x","Close console","hide"),
		},

		if #rows==0 then ui.row{grow=true,justify="center",align="center",text("No matching log lines",dark.mute,13)}
		else ui.list {
			id="tail",grow=true,count=#rows,row_height=21,follow=not s.paused,scroll_end=s.jump,
			at_end={tail=true},row=function(index)
				local level,source,message,time = table.unpack(rows[index])
				local function cell(value,color)
					return ui.text{value,wrap=false,style={font="mono",font_size=12,color=color}}
				end
				return ui.row{align="center",height=21,gap="none",copy=plain[index],tooltip="Copy line",style={padding={0,15}},
					cell(time.."  ","#95a5bf"),cell(string.format("%-5s  ",level),logColors[level]),
					cell(string.format("%-14s  ",source),"#89bafa"),cell(message,"#e1e6ef")}
			end,
		},
		s.paused and ui.row{float={bottom=10,right=18},button(dark,`{s.pending} new · Jump to live`,"live","arrow-down",true)},
		s.full and ui.row{height=32,align="center",style={background="#1b2029",padding={0,18}},
			text(`{#plain} matching lines`,dark.mute,12),space(),text("Local gateway   ·   Simulated",dark.mute,12)},
	}
end
