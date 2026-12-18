local function nodeMap(s,c)
	local machines = s.data.Computers
	local total = #machines+1
	local layouts = {
		{{0.5,0.5}},
		{{0.24,0.5},{0.76,0.5}},
		{{0.5,0.25},{0.24,0.68},{0.76,0.68}},
		{{0.24,0.29},{0.76,0.29},{0.24,0.73},{0.76,0.73}},
	}
	local points, parts = layouts[total], {}
	for i,a in points do
		for j=i+1,total do
			local b = points[j]
			local dx,dy = math.abs(a[1]-b[1]),math.abs(a[2]-b[2])
			local rising = (a[1]-b[1])*(a[2]-b[2]) < 0
			table.insert(parts,ui.column{
				area={left=math.min(a[1],b[1]),top=math.min(a[2],b[2]),width=math.max(dx,0.002),height=math.max(dy,0.01)},
				ui.line{points=if dy==0 then {0.5,0.5} elseif rising then {0,1} else {1,0},
					min=0,max=1,height=math.max(2,dy*218),stroke=1.5,dashed=i>1,style={color="#619bdf"}},
			})
		end
	end
	for i,at in points do
		local m = machines[i-1] or {"This Mac","macOS · Apple M4","Local gateway"}
		local localNode = i==1
		local info = {title=m[1],lines={m[2],m[3],"Online  ·  Just now"}}
		if not localNode then info.confirm="Revoke"; info.submit={remove="Computers",index=i-1} end
		table.insert(parts,ui.row{
			area={left=at[1]-0.14,top=at[2]-0.16,width=0.28,height=0.32},align="center",justify="center",
			ui.row{align="center",msg={dialog=info},class="action",
				style={background=if localNode then c.tint else c.card,border=true,border_color=if localNode then "#8ab8ff" else c.line,
					padding={10,14},gap=12,radius=11,shadow="0 3px 9px #172a4612"},
				glyph(if localNode then "laptop" elseif i==2 then "server" else "monitor",c.blue),
				ui.column{style={gap=1},text(m[1],c.ink,13,"semibold"),text(m[3],c.mute,11.5)},dot("#24b578"),
			},
		})
	end
	return ui.column{height=218,shrink=false,style={background=c.card,border=true,border_color=c.line,radius=13},table.unpack(parts)}
end

local function pageView(s,c,screen,window)
	local t = destination(screen)
	if t=="moltis.toml" then return configView(s,c,window) end
	if t=="Workspace files" then return workspaceView(s,c) end
	local parts, action = {}, nil
	local function push(v) table.insert(parts,v) end
	local function group(name,...)
		push(labelGroup(c,name,{...}))
	end
	local function add(name,kind,defaults)
		action=button(c,name,{edit=kind or t,title=name,defaults=defaults},"plus",true)
	end
	local function pick(label,options,desc,icon)
		return row(c,label,desc,icon,choice(s,c,label,options))
	end
	local function switch(label,desc,default)
		return row(c,label,desc,nil,toggle(s,c,label,default))
	end
	local function simulate(label,result)
		return button(c,label,{action=result})
	end
	local function searchBox(placeholder)
		push(ui.row{height=34,align="center",field(c,"query",s.query,placeholder,{field="query"})})
	end
	local function list(name,kind,build)
		local rows = {}
		for i,item in s.data[kind] do
			if matches(table.concat(item," "),s.query) then table.insert(rows,build(item,i)) end
		end
		push(labelGroup(c,name,rows))
	end
	local function details(label,title,lines)
		return button(c,label,{dialog={title=title,lines=lines}})
	end
	local function edit(i,kind)
		return button(c,"Edit",{edit=kind or t,index=i})
	end
	local function remove(i,verb,kind)
		local key=kind or t
		local title=verb.." "..s.data[key][i][1].."?"
		return button(c,verb,{dialog={title=title,lines={"This affects the preview only."},confirm=verb,submit={remove=key,index=i}}})
	end
	local function note(message)
		push(ui.row{style={padding=13,background=c.tint,radius=9},ui.text{message,style={font_size=13,color=c.blue},wrap=true}})
	end
	local function activityRows(names)
		local rows={}
		for i,v in names do
			local failed=i==2 and t~="Heartbeat"
			table.insert(rows,row(c,v,({"2 min ago","16 min ago","1 hour ago","3 hours ago","Yesterday"})[i],"clock",
				status(c,if failed then "Failed" else "Completed",failed),tool(c,"chevron-right","Details",
				{dialog={title=v,lines={if failed then "Authorization expired" else "Completed in 142 ms"}}})))
		end
		push(labelGroup(c,"Recent activity",rows))
	end

	if t=="Computers" then
		action=button(c,"Pair computer",{go=byName.Nodes.tabs[2].id},"plus",true)
		push(nodeMap(s,c))
		local rows = {}
		for i,m in s.data.Computers do
			table.insert(rows,row(c,m[1],m[2],if i==1 then "server" else "monitor",status(c,"Online"),
				text(({8,14,21})[i].." ms",c.mute,13),
				tool(c,"chevron-right","Inspect computer",{dialog={title=m[1],lines={m[2],m[3]},confirm="Revoke",submit={remove=t,index=i}}})))
		end
		push(labelGroup(c,"Paired computers",rows))
	elseif t=="Pairing" then
		group("Pair a computer",row(c,"Invite a node","Use a one-time pairing code on another computer.","network",
			details("Create code","Pair a computer",{"852 306","Sample code · Inactive outside this preview"})))
		list("Pending requests",t,function(m,i)
			return row(c,m[1],m[2],"monitor",button(c,"Reject",{remove=t,index=i}),
				button(c,"Approve",{remove=t,index=i,into="Computers"},nil,true))
		end)
	elseif t=="Appearance" then
		local modes={}
		for _,name in {"System","Light","Dark"} do
			local selected=(s.values.Theme or "System")==name
			table.insert(modes,ui.column{align="center",msg={set="Theme",choice=name},gap="small",
				ui.row{width=74,height=48,style={padding=6,radius=8,gradient="125deg, #9fd2fc, #859de6",border=selected,border_color="#1674eb"},
					ui.row{grow=true,style={radius=4,gradient=if name=="Dark" then "90deg, #313843, #151f30"
						elseif name=="Light" then "90deg, #dae3f1, #ffffff" else "125deg, #ffffff, #1a2434"}}},
				text(name,if selected then c.blue else c.ink,12)})
		end
		group("Display",ui.row{height=102,align="center",text("Theme",c.ink,14,"medium"),space(),ui.row{gap="normal",table.unpack(modes)}},
			pick("Window style",{"Automatic","macOS","Windows 11","Linux"},"Match the operating system."))
		group("Workspace",pick("Startup server",{"Last used","Local gateway","Studio"},"Connect when Moltis opens."),
			row(c,"Assistant profile",s.data.Profile[1][1],"user",tool(c,"chevron-right","Open profile",{go=byName.General.tabs[2].id})))
	elseif t=="Profile" then
		local a=s.data.Profile[1]
		group("Identity",row(c,a[1],"Assistant name","bot",edit(1)),row(c,"Your name","How your assistant addresses you.",nil,text(a[2],c.mute)))
		group("Preview",row(c,a[3].."  Hello, "..a[2].."!","I’m "..a[1]..". What are we working on today?"))
	elseif t=="Imports" then
		local rows={}
		for i,v in {"Claude","Codex","Hermes","OpenClaw"} do
			table.insert(rows,row(c,v,if i<=2 then "Configuration found" else "No local configuration","box",
				if i<=2 then button(c,"Review",{dialog={title="Import from "..v,lines={"Preferences, skills and history"},confirm="Import",submit={action="Import simulated"}}})
				else simulate("Detect","No configuration found")))
		end
		push(labelGroup(c,"Import from another assistant",rows))
	elseif t=="Speech to text" then
		action=simulate("Test input","Transcription simulated")
		group("Transcription",pick("Default provider",{"Whisper · Local","OpenAI","Disabled"},"Convert recorded messages to text.","mic"),
			pick("Language",{"Detect automatically","English","French","German"}))
		group("Providers",row(c,"Whisper","Local · large-v3","cpu",status(c,"Ready"),choice(s,c,"Model",{"large-v3","small"})),
			row(c,"OpenAI","Cloud transcription","cloud",status(c,"Connected"),edit(1,"Providers")))
	elseif t=="Text to speech" then
		group("Playback",switch("Read replies aloud"),pick("Speech provider",{"System","OpenAI","ElevenLabs"}),
			pick("Voice",{"Avery","Riley"}),pick("Speaking rate",{"1×","0.75×","1.25×","1.5×"}))
		group("Preview",row(c,"“Your morning briefing is ready.”","Audio disabled in the preview.","activity",simulate("Test","Preview simulated")))
	elseif t=="Input settings" then
		group("Microphone",pick("Input device",{"System default","MacBook microphone","USB microphone"},"No microphone access in this preview.","mic"),
			switch("Noise suppression","Reduce background sounds."))
		group("Recording",switch("Send after transcription","Review the transcript first when turned off.",false),pick("End on silence",{"2 seconds","1 second","Never"}))
	elseif t=="Voice personas" then
		add("New persona")
		list("Saved voices",t,function(v,i) return row(c,v[1],v[2],"user",edit(i)) end)
	elseif t=="Variables" then
		add("Add variable",t,{"DEMO_VARIABLE","sample"})
		note("Variables are available to tools and providers. Use fictional values only.")
		searchBox("Search variables")
		list(nil,t,function(v,i) return row(c,v[1],v[2],"code",edit(i)) end)
	elseif t=="API keys" then
		add("Create key",t,{"Workstation","Read only"})
		list("Active keys",t,function(v,i) return row(c,v[1],v[2],"lock",remove(i,"Revoke")) end)
		note("Each key grants access to the selected operations. Revoking a key disconnects clients that use it.")
	elseif t=="Connections" then
		add("Add server",t,{"Studio","https://studio.example","18789"})
		list("Saved servers",t,function(v,i)
			return row(c,v[1],v[2],"server",if i==1 then status(c,"Connected") else simulate("Connect","Connection simulated"),edit(i))
		end)
		group("Other workspaces",row(c,"Demo workspace","Explore sample data.","box",simulate("Open","Demo workspace selected")))
	elseif t=="Nearby" then
		action=simulate("Scan again","One nearby gateway")
		group("On your local network",row(c,"Studio Mini","studio-mini.local · Bonjour","monitor",
			button(c,"Pair",{add="Connections",row={"Studio Mini","studio-mini.local"}})))
		group("Discovery",switch("Find nearby gateways","Show Moltis servers advertised on this network."))
	elseif t=="Cloud" then
		action=simulate("Check deployment","No deployment found")
		group("DigitalOcean",pick("Region",{"San Francisco · SFO3","New York · NYC3","London · LON1"}),
			pick("Droplet size",{"2 vCPU · 4 GB","4 vCPU · 8 GB"}),
			row(c,"Estimated monthly cost","Illustrative pricing only.",nil,text(if s.values["Droplet size"]=="4 vCPU · 8 GB" then "$48" else "$24",c.ink)))
		group("Deployment review",row(c,"Saved estimate","Draft · No Droplet created",nil,details("Review","Estimate",{"No resources will be ordered."})))
	elseif t=="Sheprd Relay" then
		action=button(c,"Pair device",{dialog={title="Pair device",lines={"184 602","Sample code only"},confirm="Simulate pairing",
			submit={add=t,row={"Demo phone","Just now"}}}},"plus",true)
		group("Sheprd Relay",switch("Remote access","Connect a mobile client without opening a public port."))
		list("Paired devices",t,function(v,i) return row(c,v[1],v[2],"smartphone",remove(i,"Unpair")) end)
	elseif screen.parent.name=="Relay & tunnels" then
		local enabled=s.values[t]=="On" or (t=="Tailscale" and not s.values[t])
		local private=t=="Tailscale" or t=="NetBird"
		group(if private then "Private network" else "Public tunnel",
			row(c,t,if enabled then string.lower(t)..".example" else "No active connection","link",
				button(c,if enabled then "Disconnect" else "Connect",{set=t,choice=if enabled then "Off" else "On"})),
			row(c,"Start with gateway",nil,nil,toggle(s,c,t.." auto",enabled)))
		group("Connection settings",row(c,"Hostname",string.lower(t)..".example"),row(c,if private then "Private visibility" else "Gateway authentication","Required"),
			row(c,"Local destination","127.0.0.1:13131"))
	elseif t=="Providers" then
		add("Add provider",t,{"Custom endpoint","API key","https://provider.example/v1"})
		list("Connected",t,function(v,i)
			return row(c,v[1],v[2],({"aperture","triangle","bot"})[i] or "layers",status(c,"Connected"),button(c,"Test",{test=v[1]}),
				tool(c,"chevron-right","Manage "..v[1],{edit=t,index=i}))
		end)
		local available={}
		for _,v in {"Google Gemini","OpenRouter"} do
			local linked=false
			for _,installed in s.data.Providers do if installed[1]==v then linked=true end end
			if not linked then table.insert(available,row(c,v,"API key","sparkles",button(c,"Connect",{add=t,row={v,"API key"}}))) end
		end
		if #available>0 then push(labelGroup(c,"Available",available)) end
	elseif t=="Model catalog" then
		action=simulate("Detect models","Catalog refreshed")
		searchBox("Filter by model or provider")
		list(nil,t,function(v)
			return row(c,v[1],v[2],"cpu",if (s.values.defaultModel or "GPT-5")==v[1] then status(c,"Default")
				else button(c,"Set default",{set="defaultModel",choice=v[1]}))
		end)
	elseif t=="Local models" then
		list("Installed",t,function(v)
			return row(c,v[1],v[2],"box",if (s.values.loaded or "Qwen3")==v[1] then status(c,"Loaded") else button(c,"Load",{set="loaded",choice=v[1]}))
		end)
		group("Hugging Face · GGUF",row(c,"Llama 3.2","2.1 GB","box",button(c,"Download",{add=t,row={"Llama 3.2","2.1 GB"}})),
			row(c,"Mistral 7B","4.4 GB","box",button(c,"Download",{add=t,row={"Mistral 7B","4.4 GB"}})))
	elseif t=="Personas" then
		add("New agent",t,{"Writer","Writing assistant","GPT-5"})
		list("Chat agents",t,function(v,i) return row(c,v[1],v[2],"bot",i==1 and status(c,"Default"),edit(i)) end)
		local names={}
		for _,v in s.data.Personas do table.insert(names,v[1]) end
		group("Default behavior",pick("New conversations",names))
	elseif t=="Presets & modes" then
		group("Presets",switch("Research","Web search and reading tools"),switch("Coding","Workspace and shell access"))
		group("Modes",switch("Planning","Read-only tools"),switch("Writing","Document tools"))
	elseif t=="External ACP" then
		action=simulate("Refresh","One external agent found")
		group("Coding agents",row(c,"Codex","Agent Client Protocol · Local","terminal",status(c,"Available"),details("Inspect","Codex",{"Transport · stdio","Workspace · Moltis"})))
	elseif t=="Projects" then
		add("Add project",t,{"Example","~/Developer/example","work/"})
		searchBox("Search projects")
		list(nil,t,function(v,i) return row(c,v[1],v[2],"folder",status(c,"Indexed"),edit(i)) end)
	elseif t=="Memory search" then
		group(nil,row(c,"Memory index","QMD · 42 files · 184 chunks","layout-grid",status(c,"Up to date")))
		searchBox("Search memory by keyword")
		list("Indexed memory",t,function(v) return row(c,v[1],v[2],"file-text",details("Read",v[1],{v[2]})) end)
	elseif t=="Installed" or t=="Datasets" then
		searchBox(if t=="Installed" then "Filter skills" else "Filter datasets")
		list(nil,t,function(v) return row(c,v[1],v[2],screen.parent.icon,toggle(s,c,t..v[1])) end)
	elseif t=="Repositories" then
		add("Install repository",t,{"owner/repo","Community skills"})
		list("Installed repositories",t,function(v) return row(c,v[1],v[2],"git-branch",simulate("Update","Repository up to date")) end)
	elseif t=="ClawHub" then
		searchBox("Search the ClawHub registry")
		local rows={}
		for _,v in {"Git assistant","Calendar digest","Docker tools","Reading list"} do
			local installed=false
			for _,skill in s.data.Installed do if skill[1]==v then installed=true end end
			if matches(v,s.query) then table.insert(rows,row(c,v,"Community","sparkles",if installed then status(c,"Installed")
				else button(c,"Install",{add="Installed",row={v,"Community"}}))) end
		end
		push(card(c,rows))
	elseif t=="Servers" then
		add("Add server",t,{"Local tools","stdio","npx"})
		list("Configured servers",t,function(v,i)
			return row(c,v[1],v[2],"server",status(c,"Running"),details("Tools",v[1],if i==1 then {"read_file","list_directory","search_files"} else {"list_issues","get_pull_request"}),edit(i))
		end)
	elseif t=="Defaults" then
		group("Global MCP settings",pick("Tool call timeout",{"30 seconds","15 seconds","60 seconds","2 minutes"}),
			switch("Reconnect automatically","Retry interrupted connections."))

	elseif t=="Channels" then
		action=button(c,"Add channel",{go=screen.id+1},"plus",true)
		list("Connected channels",t,function(v,i) return row(c,v[1],v[2],"message-square",status(c,"Connected"),edit(i)) end)
		group("Access requests",row(c,"Pending senders","Review people waiting for approval.","user",
			button(c,"Review "..#s.data.Senders,{go=screen.id+2})))
	elseif t=="Add channel" then
		searchBox("Find a channel")
		local rows={}
		for _,v in {"Telegram","Discord","Slack","Matrix","WhatsApp","Signal","MS Teams","Nostr"} do
			local index=nil
			for i,account in s.data.Channels do if account[1]==v then index=i end end
			if matches(v,s.query) then table.insert(rows,row(c,v,"Demo account","message-square",
				button(c,if index then "Configure" else "Add",{edit="Channels",title=v,index=index,defaults={v,"default","Allowlist","","{}"}}))) end
		end
		push(card(c,rows))
	elseif t=="Senders" then
		list("Pending requests",t,function(v,i) return row(c,v[1],v[2],"user",remove(i,"Deny"),
			button(c,"Approve",{remove=t,index=i,into="Approved"},nil,true)) end)
		list("Approved senders","Approved",function(v,i) return row(c,v[1],"Direct messages","user",remove(i,"Revoke","Approved")) end)
	elseif t=="Connectors" then
		add("Add account",t,{"GitHub","Team"})
		list("Connected accounts",t,function(v,i) return row(c,v[1],v[2],"link",
			status(c,if i==2 then "Sign in again" else "Connected",i==2),simulate("Test",v[1].." checked"),simulate("Sync",v[1].." sync simulated")) end)
	elseif t=="Sync runs" then
		activityRows({"GitHub","Calendar","Drive","GitHub","Drive"})
	elseif t=="Cron jobs" then
		add("New job",t,{"Evening review","0 18 * * *","America/Los_Angeles","Agent turn"})
		list("Scheduled tasks",t,function(v,i) return row(c,v[1],v[2],"clock",toggle(s,c,t..v[1]),simulate("Run",v[1].." completed"),edit(i)) end)
	elseif t=="Heartbeat" then
		action=simulate("Run now","Heartbeat complete")
		group("Proactive checks",switch("Enable heartbeat","Run a recurring check while idle."),
			pick("Check interval",{"30 minutes","15 minutes","1 hour","4 hours"}),
			row(c,"Custom prompt","Defaults to HEARTBEAT.md",nil,field(c,"prompt",s.prompt or "","Check for overdue tasks",{field="prompt"},{width=275,grow=false})))
		activityRows({"Heartbeat","Heartbeat"})
	elseif t=="Webhooks" or t=="Hooks" then
		if t=="Webhooks" then add("New webhook",t,{"Build events","Bearer token"}) else action=simulate("Reload","Hooks reloaded") end
		list(if t=="Webhooks" then "Inbound webhooks" else "Lifecycle hooks",t,function(v,i)
			return row(c,v[1],v[2],if t=="Webhooks" then "link" else "code",toggle(s,c,t..v[1]),
				t=="Webhooks" and details("Deliveries","Recent deliveries",{"push · 2 min ago","pull_request · 16 min ago"}),edit(i))
		end)
	elseif t=="History" then
		activityRows({"Heartbeat","Inbox summary","Refresh index","Morning briefing","Team digest"})
	elseif t=="Containers" then
		list("Apple Container",t,function(v,i) return row(c,v[1],v[2],"box",status(c,"Running"),remove(i,"Stop")) end)
		group("Maintenance",row(c,"Sandbox daemon","Restart the local container service.",nil,simulate("Restart","Restart simulated")),
			row(c,"Remove all containers","Stops all running sample jobs.",nil,
				button(c,"Remove all",{dialog={title="Remove all containers?",lines={"Only sample jobs will stop."},confirm="Remove all",submit="remove-all"}})))
	elseif t=="Images" then
		action=button(c,"Prune unused",{dialog={title="Prune unused images?",lines={"Keep images used by running containers."},confirm="Prune",submit="prune"}})
		list("Cached images",t,function(v) return row(c,v[1],v[2],"box",text(v[3],c.mute,13)) end)
	elseif t=="Service" then
		group("Local gateway",row(c,"Daemon","127.0.0.1:13131 · Uptime 4h 32m","server",status(c,"Running")),
			switch("GraphQL endpoint","Expose the gateway API at /graphql."))
		group("Maintenance",row(c,"Restart gateway","Reconnect desktop clients.",nil,simulate("Restart","Gateway restart simulated")),
			row(c,"Restart daemon","Restart the background service.",nil,simulate("Restart","Daemon restart simulated")))
	elseif t=="Overview" then
		action=choice(s,c,"Metrics range",{"Last 24 hours","Last hour","Last 7 days"})
		local stats={}
		for _,pair in {{"Completions","1,284"},{"Total tokens","2.46M"},{"Tool calls","3,692"},{"Active sessions","12"}} do
			table.insert(stats,ui.column{grow=true,style={gap=7,background=c.card,border=true,border_color=c.line,radius=11,padding=15},
				text(pair[1],c.mute,12),text(pair[2],c.ink,24,"semibold")})
		end
		push(ui.row{style={gap=10},table.unpack(stats)})
		push(ui.column{style={gap=10,background=c.card,border=true,border_color=c.line,radius=11,padding=16},
			ui.row{text("Completions",c.ink,14,"medium"),space(),status(c,"Live")},
			ui.line{points={7,9,8,11,5,6,14,17,16,25,23,31,26,26,18,22,24,36,27,33,29,35,42,32,37},
				height=128,stroke=2,area=true,min=0,style={color="#3381f1",background="#3984f12b"}},
			ui.row{text(s.values["Metrics range"] or "Last 24 hours",c.mute,12),space(),text("Now",c.mute,12)}})
		group("Services",row(c,"Gateway","Uptime 4h 32m","server",status(c,"Healthy")),row(c,"MCP servers","2 of 2 online","link",status(c,"Healthy")))
	elseif t=="Usage" then
		local rows={}
		for i,v in {"OpenAI","Anthropic","Ollama"} do
			local percentage=({52,35,13})[i]
			table.insert(rows,row(c,v,({"1.28M tokens","861K tokens","319K tokens"})[i],"cpu",
				ui.row{width=200,height=7,style={background=c.pale,radius=4},
					ui.row{width=2*percentage,height=7,style={background="#3483ed",radius=4}}},text(percentage.."%",c.mute,13)))
		end
		push(labelGroup(c,"Tokens by provider",rows))
		group("Token breakdown",row(c,"Input tokens","1.92M"),row(c,"Output tokens","540K"))
	elseif t=="Network audit" then
		action=choice(s,c,"Decisions",{"All","Allowed","Denied"})
		group("Proxy decisions",row(c,"Last 24 hours","1,220 requests",nil,status(c,"1,212 allowed"),status(c,"8 denied",true)))
		searchBox("Filter by domain")
		local rows={}
		for i,v in s.data[t] do
			local filter=s.values.Decisions or "All"
			if matches(v[1],s.query) and (filter=="All" or filter==v[2]) then
				table.insert(rows,row(c,v[1],`HTTPS · 443 · {i} min ago`,"link",status(c,v[2],v[2]=="Denied"),
					details("Inspect",v[1],{v[2],"Source · Research sandbox"})))
			end
		end
		push(card(c,rows))
	end
	return ui.column{style={gap=19},table.unpack(parts)},action
end
