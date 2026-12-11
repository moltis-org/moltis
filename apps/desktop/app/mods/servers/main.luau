-- Servers & Connection Manager: switch between Local ("This computer") and
-- Remote Moltis servers (Direct HTTPS, SSH Tunnel, or Nearby LAN mDNS).

type State = {
	kind: string,
	name: string,
	url: string,
	destination: string,
	remote_port: string,
	tls: boolean,
	error: string?,
}

return mod {
	title = "Servers",

	styles = {
		[".srv-page"] = { padding = { 24, 32 }, gap = 20 },
		[".srv-section"] = { gap = 10 },
		[".srv-card"] = {
			background = "card",
			border = true,
			border_color = "border",
			radius = 10,
			padding = { 12, 14 },
			gap = 10,
		},
		[".srv-card:active"] = { border_color = "accent" },
		[".srv-form"] = {
			background = "card",
			border = true,
			border_color = "border",
			radius = 12,
			padding = { 16, 18 },
			gap = 12,
		},
	},

	init = function(): State
		return {
			kind = "direct",
			name = "",
			url = "https://",
			destination = "",
			remote_port = "18789",
			tls = true,
			error = nil,
		}
	end,

	update = function(state: State, msg: any)
		if type(msg) == "table" and msg.kind then
			state.kind = msg.kind
			state.error = nil
		elseif type(msg) == "table" and msg.msg == "name" then
			state.name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "url" then
			state.url = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "destination" then
			state.destination = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "remote_port" then
			state.remote_port = msg.value or ""
		elseif msg == "toggle-tls" then
			state.tls = not state.tls
		elseif msg == "add-server" then
			state.error = nil
			local payload: any = { kind = state.kind, name = state.name }
			if state.kind == "direct" then
				payload.url = state.url
			else
				payload.destination = state.destination
				payload.remote_port = tonumber(state.remote_port) or 18789
				payload.tls = state.tls
			end
			return state, { { to = "provider:moltis", msg = { add_server = payload, id = "add-server" } } }
		elseif type(msg) == "table" and msg.connect_server then
			return state, {
				{ to = "provider:moltis", msg = { select_server = msg.connect_server } },
				{ to = "shell", msg = { page = "chat" } },
			}
		elseif type(msg) == "table" and msg.connect_nearby then
			return state, {
				{
					to = "provider:moltis",
					msg = {
						add_server = { kind = "direct", name = msg.connect_nearby.name, url = msg.connect_nearby.url },
						id = "add-server",
					},
				},
			}
		elseif type(msg) == "table" and msg.reply == "add-server" then
			if msg.ok then
				state.name = ""
				state.url = "https://"
				state.destination = ""
				state.error = nil
				return state, { { to = "shell", msg = { page = "chat" } } }
			else
				state.error = msg.error or "Could not add server"
			end
		end
	end,

	view = function(state: State, app: any)
		local m = app.moltis
		local servers = (m and m.servers) or {}
		local active_id = m and m.active_server and m.active_server.id
		local nearby = (m and m.nearby) or {}
		local scanning = m and m.scanning_nearby == true
		local supports_ssh = m and m.supports_ssh == true
		local supports_mdns = m and m.supports_mdns == true

		local server_cards: { any } = {}
		for _, srv in servers do
			local is_active = srv.id == active_id
			table.insert(
				server_cards,
				ui.row {
					key = srv.id,
					class = "srv-card",
					state = if is_active then "active" else nil,
					align = "center",
					ui.icon { name = if srv.is_local then "cpu" elseif srv.kind == "ssh" then "terminal" else "globe", size = "normal" },
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { srv.name, weight = "semibold" },
							is_active and ui.text {
								if m and m.connected then "Connected" else "Selected",
								size = "small",
								tone = "muted",
							},
						},
						ui.text {
							if srv.is_local
								then srv.address .. " · Background daemon (keeps running when you close the app)"
								else srv.address,
							size = "small",
							tone = "muted",
						},
					},
					srv.is_local and is_active and m and m.connected and ui.row {
						gap = "small",
						ui.button {
							"Restart",
							icon = "rotate-cw",
							small = true,
							variant = "outline",
							tooltip = "Restart the background Moltis daemon service",
							to = "provider:moltis",
							msg = { restart_local_daemon = true },
						},
						ui.button {
							"Stop",
							icon = "square",
							small = true,
							variant = "ghost",
							tooltip = "Stop the background Moltis daemon service",
							to = "provider:moltis",
							msg = { stop_local_daemon = true },
						},
					},
					not is_active and ui.button {
						"Connect",
						small = true,
						variant = "primary",
						msg = { connect_server = srv.id },
					},
					not srv.is_local and ui.button {
						icon = "trash-2",
						small = true,
						variant = "ghost",
						tooltip = "Remove server",
						to = "provider:moltis",
						msg = { remove_server = srv.id },
					},
				}
			)
		end

		local nearby_cards: { any } = {}
		for _, n in nearby do
			table.insert(
				nearby_cards,
				ui.row {
					key = string.sub(string.gsub("nearby_" .. tostring(n.url), "[^%w_%-]", "_"), 1, 64),
					class = "srv-card",
					align = "center",
					ui.icon { name = "wifi", size = "normal" },
					ui.column {
						grow = true,
						gap = "none",
						ui.text { n.name, weight = "semibold" },
						ui.text {
							n.url .. (if n.version then " · v" .. n.version else ""),
							size = "small",
							tone = "muted",
						},
					},
					ui.button {
						"Add & Connect",
						small = true,
						variant = "outline",
						msg = { connect_nearby = { name = n.name, url = n.url } },
					},
				}
			)
		end

		return ui.column {
			class = "srv-page",
			grow = true,
			scroll = true,
			ui.row {
				align = "center",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { "Servers & Connection", size = "title", weight = "semibold" },
					ui.text {
						if m and m.allows_local
							then "Run Moltis locally on this computer or connect as a Remote Assistant to any Moltis server."
							else "Remote Assistant mode: connect to Moltis servers over HTTPS, LAN mDNS, or SSH tunnel.",
						size = "small",
						tone = "muted",
					},
				},
				ui.button {
					"Back to Chat",
					icon = "arrow-left",
					variant = "outline",
					to = "shell",
					msg = { page = "chat" },
				},
			},
			ui.column {
				class = "srv-section",
				ui.text { "Available Servers", weight = "semibold" },
				#server_cards > 0 and ui.column { gap = "small", table.unpack(server_cards) }
					or ui.text { "No servers saved yet. Add one below to connect.", size = "small", tone = "muted" },
				ui.row {
					class = "srv-card",
					state = if m and m.demo then "active" else nil,
					align = "center",
					ui.icon { name = "sparkles", size = "normal" },
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { "Demo Workspace", weight = "semibold" },
							ui.row {
								class = "tag-pill",
								state = if m and m.demo then "accent" else nil,
								ui.text { if m and m.demo then "Active" else "Offline Preview", size = "small" },
							},
						},
						ui.text {
							"Interactive in-memory playground with sample chats, streaming tool calls, approvals, channels, metrics, and settings — no daemon required.",
							size = "small",
							tone = "muted",
							wrap = true,
						},
					},
					if m and m.demo
						then ui.button {
							"Exit Demo",
							small = true,
							variant = "outline",
							to = "provider:moltis",
							msg = { exit_demo = true },
						}
						else ui.button {
							"Enter Demo Mode",
							icon = "sparkles",
							small = true,
							variant = "primary",
							to = "provider:moltis",
							msg = { enter_demo = true },
						},
				},
			},
			supports_mdns and ui.column {
				class = "srv-section",
				ui.row {
					align = "center",
					ui.text { "Nearby on Local Network", weight = "semibold" },
					ui.spacer(),
					ui.button {
						if scanning then "Scanning…" else "Scan LAN",
						icon = if scanning then "loader-circle" else "radar",
						small = true,
						variant = "outline",
						disabled = scanning,
						to = "provider:moltis",
						msg = { scan_nearby = true },
					},
				},
				#nearby_cards > 0 and ui.column { gap = "small", table.unpack(nearby_cards) }
					or ui.text {
						if scanning then "Listening for _moltis._tcp daemons…" else "Click Scan LAN to discover Moltis daemons on your network.",
						size = "small",
						tone = "muted",
					},
			},
			ui.column {
				class = "srv-form",
				ui.text { "Add a Remote Server", weight = "semibold" },
				ui.row {
					gap = "small",
					ui.button {
						"Direct HTTPS",
						icon = "globe",
						small = true,
						variant = if state.kind == "direct" then "primary" else "outline",
						msg = { kind = "direct" },
					},
					supports_ssh and ui.button {
						"SSH Tunnel",
						icon = "terminal",
						small = true,
						variant = if state.kind == "ssh" then "primary" else "outline",
						msg = { kind = "ssh" },
					},
				},
				ui.input {
					id = "srv-name",
					value = state.name,
					placeholder = "Display name (optional, e.g. Home Server)",
					change = "name",
				},
				state.kind == "direct" and ui.input {
					id = "srv-url",
					value = state.url,
					placeholder = "https://moltis.example.com:18789",
					change = "url",
				},
				state.kind == "ssh" and ui.column {
					gap = "small",
					ui.input {
						id = "srv-ssh-dest",
						value = state.destination,
						placeholder = "user@host or ~/.ssh/config alias",
						change = "destination",
					},
					ui.row {
						gap = "small",
						align = "center",
						ui.input {
							id = "srv-ssh-port",
							value = state.remote_port,
							placeholder = "Remote daemon port (18789)",
							change = "remote_port",
							width = 200,
						},
						ui.button {
							if state.tls then "Remote TLS: On" else "Remote TLS: Off",
							small = true,
							variant = "outline",
							msg = "toggle-tls",
						},
					},
				},
				state.error and ui.column {
					class = "error-box",
					ui.text { state.error, size = "small", wrap = true },
				},
				ui.row {
					gap = "small",
					ui.button {
						"Add & Connect",
						icon = "plus",
						variant = "primary",
						msg = "add-server",
					},
				},
			},
		}
	end,
}
