-- Servers & Connection Manager: switch between Local ("This computer") and
-- Remote Moltis servers (Direct HTTPS, SSH Tunnel, or Nearby LAN mDNS).

type Review = {
	submitted: boolean,
	droplet_id: string?,
	deployment_id: string,
	quote: { region: string, size: string, hourly_usd: number, monthly_usd: number },
}

type State = {
	generation: number?,
	active_id: string?,
	connected: boolean?,
	data_epoch: number?,
	cloud_serial: number,
	cloud_ticket: string?,
	cloud_revision: string?,
	cloud_open: boolean,
	cloud_busy: boolean,
	cloud_check: ("pending" | "verified")?,
	cloud_token: string,
	cloud_size: string,
	cloud_region: string,
	cloud_review: Review?,
	cloud_error: string?,
	kind: string,
	name: string,
	url: string,
	destination: string,
	gateway_key: string,
	key_serial: number,
	adding: boolean,
	remote_port: string,
	tls: boolean,
	error: string?,
	server_error: string?,
}

local function context(state: State): any
	return { generation = state.generation, server_id = state.active_id, data_epoch = state.data_epoch, connected = state.connected }
end

local function clear_gateway_key(state: State)
	state.key_serial += 1
	state.gateway_key = ""
end

local function reset_cloud(state: State)
	state.cloud_serial += 1
	state.cloud_open = false
	state.cloud_busy = false
	state.cloud_check = nil
	state.cloud_token = ""
	state.cloud_ticket = nil
	state.cloud_revision = nil
	state.cloud_review = nil
	state.cloud_error = nil
end

return mod {
	title = "Servers",
	subscribe = { "provider/moltis" },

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
			cloud_serial = 0,
			cloud_open = false,
			cloud_busy = false,
			cloud_token = "",
			cloud_size = "s-1vcpu-1gb",
			cloud_region = "nyc3",
			kind = "direct",
			name = "",
			url = "https://",
			destination = "",
			gateway_key = "",
			key_serial = 0,
			adding = false,
			remote_port = "18789",
			tls = true,
			error = nil,
		}
	end,

	update = function(state: State, msg: any)
		if msg == "leave-workspace" then
			clear_gateway_key(state)
			if not state.cloud_open and not state.cloud_error then return state end
			msg = { cloud_action = "cancel", serial = state.cloud_serial }
		end
		if type(msg) == "table" and msg.topic == "provider/moltis" then
			local generation = msg.value and msg.value.generation
			local active_id = msg.value and msg.value.active_server and msg.value.active_server.id
			local connected = msg.value and msg.value.connected == true
			local epoch = msg.value and msg.value.data_epoch
			if generation ~= state.generation or active_id ~= state.active_id then
				clear_gateway_key(state)
			end
			if generation ~= state.generation or active_id ~= state.active_id
				or connected ~= state.connected or epoch ~= state.data_epoch then
				reset_cloud(state)
				state.generation = generation
				state.active_id = active_id
				state.connected = connected
				state.data_epoch = epoch
			end
		elseif type(msg) == "table" and msg.cloud_action then
			if msg.serial ~= state.cloud_serial then return state end
			local action = msg.cloud_action
			local request: any = { action = action, context = context(state), ticket = state.cloud_ticket }
			if action == "cancel" then
				reset_cloud(state)
				if not request.ticket then return state end
			elseif state.cloud_busy then
				return state
			elseif action == "open" then
				if state.cloud_open then return state end
			elseif not request.ticket then
				return state
			elseif action == "quote" and not state.cloud_review and state.cloud_token ~= "" then
				request.token = state.cloud_token
				request.size = state.cloud_size
				request.region = state.cloud_region
				request.revision = state.cloud_revision
			elseif action == "recover" and state.cloud_review and state.cloud_review.submitted and state.cloud_token ~= "" then
				request.deployment_id = state.cloud_review.deployment_id
				request.token = state.cloud_token
			elseif action == "discard" and state.cloud_review and not state.cloud_review.submitted then
				request.deployment_id = state.cloud_review.deployment_id
			else
				return state
			end
			if action ~= "cancel" then
				state.cloud_serial += 1
				state.cloud_token = ""
				state.cloud_open = true
				state.cloud_busy = true
				state.cloud_check = if action == "recover" then "pending" else nil
				state.cloud_error = nil
			end
			request.serial = state.cloud_serial
			return state, { { to = "provider:moltis", msg = { cloud_review = request } } }
		elseif type(msg) == "table" and msg.reply == "cloud-review" then
			local target = msg.context
			if not state.cloud_busy or msg.serial ~= state.cloud_serial or type(target) ~= "table"
				or target.server_id ~= state.active_id or target.generation ~= state.generation
				or target.data_epoch ~= state.data_epoch or target.connected ~= state.connected then
				return state
			end
			local previous = state.cloud_review
			local checking = state.cloud_check == "pending"
			reset_cloud(state)
			if msg.ok and msg.ticket and msg.revision then
				if checking then
					local current = msg.data
					if not previous or not current or not current.submitted or not current.droplet_id
						or msg.revision ~= previous.deployment_id or current.deployment_id ~= previous.deployment_id
						or (previous.droplet_id and previous.droplet_id ~= current.droplet_id) then
						state.cloud_error = "Deployment changed. Open the saved review again."
						return state
					end
					state.cloud_check = "verified"
				end
				state.cloud_open = true
				state.cloud_ticket = msg.ticket
				state.cloud_revision = msg.revision
				state.cloud_review = msg.data
			else
				state.cloud_error = msg.error or "Could not open deployment review"
			end
		elseif type(msg) == "table" and msg.serial == state.cloud_serial and state.cloud_ticket and not state.cloud_busy then
			if msg.msg == "cloud-token" then state.cloud_token = msg.value or ""
			elseif msg.msg == "cloud-size" then state.cloud_size = msg.value or ""
			elseif msg.msg == "cloud-region" then state.cloud_region = msg.value or "" end
		elseif type(msg) == "table" and msg.kind then
			if state.adding then return state end
			clear_gateway_key(state)
			if msg.kind == "private_ssh" then
				state.remote_port = "13131"
			elseif state.kind == "private_ssh" then
				state.remote_port = "18789"
			end
			state.kind = msg.kind
			state.error = nil
		elseif type(msg) == "table" and msg.msg == "name" then
			state.name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "url" then
			state.url = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "destination" then
			if state.destination ~= msg.value then clear_gateway_key(state) end
			state.destination = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "gateway-key" then
			if msg.key_serial == state.key_serial and state.kind == "private_ssh" and not state.adding then
				state.gateway_key = msg.value or ""
			end
		elseif type(msg) == "table" and msg.msg == "remote_port" then
			if state.remote_port ~= msg.value then clear_gateway_key(state) end
			state.remote_port = msg.value or ""
		elseif msg == "toggle-tls" then
			state.tls = not state.tls
		elseif msg == "add-server" then
			if state.adding then return state end
			state.error = nil
			local payload: any = { kind = state.kind, name = state.name }
			if state.kind == "direct" then
				payload.url = state.url
			else
				local port = tonumber(state.remote_port)
				if not port or port < 1 or port > 65535 or port % 1 ~= 0 then
					state.error = "Enter a remote port from 1 to 65535."
					return state
				end
				payload.destination = state.destination
				payload.remote_port = port
				if state.kind == "private_ssh" then
					if state.gateway_key == "" or state.destination == "" then return state end
					payload.api_key = state.gateway_key
					clear_gateway_key(state)
				else
					payload.tls = state.tls
				end
			end
			state.adding = true
			return state, { { to = "provider:moltis", msg = { add_server = payload, id = "add-server" } } }
		elseif type(msg) == "table" and msg.connect_server then
			if msg.generation and msg.generation ~= state.generation then return state end
			clear_gateway_key(state)
			state.cloud_token = ""
			state.server_error = nil
			return state, {
				{ to = "provider:moltis", msg = { select_server = msg.connect_server, id = "select-server", expected_generation = state.generation } },
			}
		elseif type(msg) == "table" and (msg.reply == "select-server" or msg.reply == "remove-server") then
			if not msg.ok then
				state.server_error = msg.error or "Could not update saved servers."
				return state
			end
			state.server_error = nil
			if msg.reply == "select-server" then
				return state, { { to = "shell", msg = { page = "chat" } } }
			end
		elseif type(msg) == "table" and msg.connect_nearby then
			if state.adding then return state end
			clear_gateway_key(state)
			state.cloud_token = ""
			state.adding = true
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
			state.adding = false
			clear_gateway_key(state)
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
		local function cloud(action: string): any
			return { cloud_action = action, serial = state.cloud_serial }
		end
		local servers = (m and m.servers) or {}
		local active = m and m.active_server
		local active_id = active and active.id
		local manage_local = active_id and active.is_local == true and active.kind == "direct"
			and m.allows_local == true and m.connected == true and not m.demo and type(m.generation) == "number"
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
					manage_local and is_active and srv.is_local and srv.kind == "direct" and ui.row {
						gap = "small",
						ui.button {
							"Restart",
							icon = "rotate-cw",
							small = true,
							variant = "outline",
							tooltip = "Restart the background Moltis daemon service",
							to = "provider:moltis",
							msg = { restart_local_daemon = true, server_id = active_id, generation = m.generation },
						},
						ui.button {
							"Stop",
							icon = "square",
							small = true,
							variant = "ghost",
							tooltip = "Stop the background Moltis daemon service",
							to = "provider:moltis",
							msg = { stop_local_daemon = true, server_id = active_id, generation = m.generation },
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
						msg = { remove_server = srv.id, id = "remove-server" },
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
				state.server_error and ui.text { state.server_error, wrap = true },
				#server_cards > 0 and ui.column { gap = "small", table.unpack(server_cards) }
					or ui.text { "No servers saved yet. Add one below to connect.", size = "small", tone = "muted" },
				manage_local and m.can_start_desktop and ui.row {
					class = "srv-card",
					align = "center",
					ui.icon { name = "sparkles" },
					ui.column {
						grow = true, gap = "none",
						ui.text { "Moltis Desktop", weight = "semibold" },
						ui.text {
							"Start with the bundled Moltis on this Mac. Your current chats and settings stay separate.",
							size = "small", tone = "muted", wrap = true,
						},
					},
					ui.button {
						"Set up a new assistant", variant = "primary", to = "provider:moltis",
						msg = { select_server = "desktop-local", id = "select-server", server_id = active_id, generation = m.generation },
					},
				},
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
			ui.column {
				class = "srv-form",
				ui.text { "DigitalOcean deployment review", weight = "semibold" },
				(not state.cloud_open or state.cloud_error) and ui.button { "Open saved review", msg = cloud("open"), disabled = state.cloud_busy },
				state.cloud_open and ui.button { if state.cloud_busy then "Cancel lookup" else "Close review", msg = cloud("cancel") },
				state.cloud_busy and ui.text { "Loading deployment review…" },
				state.cloud_open and not state.cloud_busy and not state.cloud_review and ui.column {
					gap = "small",
					ui.text { "Look up current prices with a token scoped to account:read, sizes:read and regions:read. Reviewing a size is free.", wrap = true },
					-- Let the masked editor own live text. An id or a bound secret
					-- value also exposes that text through Moonframe's view tree.
					ui.input { secret = true, value = if state.cloud_token == "" then "" else nil, placeholder = "DigitalOcean read token", change = { msg = "cloud-token", serial = state.cloud_serial } },
					ui.text { "Region" },
					ui.input { id = "cloud-region", value = state.cloud_region, change = { msg = "cloud-region", serial = state.cloud_serial } },
					ui.text { "Droplet size" },
					ui.input { id = "cloud-size", value = state.cloud_size, change = { msg = "cloud-size", serial = state.cloud_serial } },
					ui.button { "Look up and save price", msg = cloud("quote"), disabled = state.cloud_token == "" or state.cloud_region == "" or state.cloud_size == "" },
				},
				state.cloud_review and not state.cloud_busy and ui.column {
					gap = "small",
					ui.text { state.cloud_review.quote.size .. " in " .. state.cloud_review.quote.region },
					ui.text { string.format("Base compute estimate: $%g/hour, $%g/month (USD)", state.cloud_review.quote.hourly_usd, state.cloud_review.quote.monthly_usd), wrap = true },
					not state.cloud_review.submitted and ui.text { "Saved estimate only. Prices can change. Additional usage and taxes may apply. No Droplet has been ordered.", wrap = true },
					ui.text { "Deployment ID: " .. state.cloud_review.deployment_id, size = "small" },
					not state.cloud_review.submitted and ui.button { "Discard estimate", msg = cloud("discard"), disabled = state.cloud_busy },
					state.cloud_review.droplet_id and ui.text { "Droplet ID: " .. state.cloud_review.droplet_id },
					state.cloud_review.submitted and ui.column {
						gap = "small",
						ui.text {
							if state.cloud_check == "verified" then "Verified this Droplet in the original DigitalOcean account."
							elseif state.cloud_review.droplet_id then "Saved ID only. Check the original account to verify this Droplet again."
							else "The creation request may have reached DigitalOcean. Check the original account for this deployment.",
							wrap = true,
						},
						ui.text { "Use a token with account:read, droplet:read and tag:read.", wrap = true },
						ui.input { secret = true, value = if state.cloud_token == "" then "" else nil, placeholder = "DigitalOcean read token", change = { msg = "cloud-token", serial = state.cloud_serial } },
						ui.button { "Check for existing Droplet", msg = cloud("recover"), disabled = state.cloud_busy or state.cloud_token == "" },
					},
				},
				state.cloud_error and ui.text { state.cloud_error, wrap = true },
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
					supports_ssh and ui.button {
						"Private gateway",
						small = true,
						variant = if state.kind == "private_ssh" then "primary" else "outline",
						msg = { kind = "private_ssh" },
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
				state.kind ~= "direct" and ui.column {
					gap = "small",
					ui.text { "Verify the host key in your SSH client first. Unknown or changed keys block the connection.", wrap = true },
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
						state.kind == "ssh" and ui.button {
							if state.tls then "Remote TLS: On" else "Remote TLS: Off",
							small = true,
							variant = "outline",
							msg = "toggle-tls",
						},
					},
					state.kind == "private_ssh" and ui.column {
						gap = "small",
						ui.text { "For a configured Moltis gateway serving HTTP on remote loopback. Desktop verifies your Moltis API key over SSH before saving it in the keychain.", wrap = true },
						ui.input { secret = true, value = if state.gateway_key == "" then "" else nil, change = { msg = "gateway-key", key_serial = state.key_serial }, placeholder = "Moltis API key (mk_…)" },
					},
				},
				state.error and ui.column {
					class = "error-box",
					ui.text { state.error, size = "small", wrap = true },
				},
				ui.row {
					gap = "small",
					ui.button {
						if state.adding then "Connecting…" elseif state.kind == "private_ssh" then "Verify & Connect" else "Add & Connect",
						disabled = state.adding or (state.kind == "private_ssh" and (state.gateway_key == "" or state.destination == "")),
						icon = "plus",
						variant = "primary",
						msg = "add-server",
					},
				},
			},
		}
	end,
}
