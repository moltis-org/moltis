-- Nodes & Sandboxes workspace: manage connected companion nodes & pairing
-- approvals, plus sandbox containers (Docker / Apple Container), cached
-- sandbox images, disk usage, and container cleanup.

local settings_tabs = use "settings-tabs"
local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	tab: string,
	loading: boolean,
	nodes: { any },
	pairing: any,
	confirm_clean: boolean,
	containers: { any },
	images: { any },
	disk_usage: any,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function http_req(method: string, path: string, body: any, id: string): any
	return { to = "provider:moltis", msg = { http = { method = method, path = path, body = body }, id = id } }
end

local function load_all(): { any }
	return {
		rpc("node.list", {}, "nd-list"),
		rpc("node.pair.list", {}, "nd-pair"),
		http_req("GET", "/api/sandbox/containers", nil, "sb-containers"),
		http_req("GET", "/api/images/cached", nil, "sb-images"),
		http_req("GET", "/api/sandbox/disk-usage", nil, "sb-disk"),
	}
end

local function initial_state(): State
	return {
		tab = "nodes",
		loading = false,
		nodes = {},
		pairing = nil,
		confirm_clean = false,
		containers = {},
		images = {},
		disk_usage = nil,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Nodes & Sandboxes",
	subscribe = { "provider/moltis" },

	init = initial_state,

	update = function(state: State, msg: any)
		if msg == "load" then
			state.loading = true
			state.error = nil
			return state, load_all()
		elseif type(msg) == "table" and type(msg.skin_override) == "string" then
			state.skin_override = msg.skin_override
			return state
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			if msg.value and state.generation ~= msg.value.generation then
				local skin_override = state.skin_override
				state = initial_state()
				state.skin_override = skin_override
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and state.pairing == nil and not state.loading and not state.error then
				state.loading = true
				return state, load_all()
			end
		elseif type(msg) == "table" and msg.tab then
			state.confirm_clean = false
			state.tab = msg.tab
			state.notice = nil
			state.error = nil
			if msg.sync then
				return state, { { to = "settings-window", msg = { sync_location = { page = "nodes", tab = state.tab } } } }
			end
		elseif type(msg) == "table" and msg.approve_pair then
			return state, { rpc("node.pair.approve", { id = msg.approve_pair }, "nd-mutated") }
		elseif type(msg) == "table" and msg.reject_pair then
			return state, { rpc("node.pair.reject", { id = msg.reject_pair }, "nd-mutated") }
		elseif type(msg) == "table" and msg.revoke_device then
			return state, { rpc("device.token.revoke", { deviceId = msg.revoke_device }, "nd-mutated") }
		elseif type(msg) == "table" and msg.stop_container then
			return state, { http_req("POST", `/api/sandbox/containers/{msg.stop_container}/stop`, nil, "nd-mutated") }
		elseif type(msg) == "table" and msg.delete_container then
			return state, { http_req("DELETE", `/api/sandbox/containers/{msg.delete_container}`, nil, "nd-mutated") }
		elseif msg == "ask-clean" then
			state.confirm_clean = true
		elseif msg == "cancel-clean" then
			state.confirm_clean = false
		elseif msg == "clean-containers" and state.confirm_clean then
			state.confirm_clean = false
			return state, { http_req("POST", "/api/sandbox/containers/clean", nil, "nd-mutated") }
		elseif msg == "restart-sandbox" then
			return state, { http_req("POST", "/api/sandbox/daemon/restart", nil, "nd-mutated") }
		elseif msg == "prune-images" then
			return state, { http_req("DELETE", "/api/images/cached", nil, "nd-mutated") }
		elseif type(msg) == "table" and msg.reply == "nd-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.nodes = msg.data.nodes or msg.data
				local n = #state.nodes
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "nodes",
								active = n > 0,
								badge = if n > 0 then tostring(n) else nil,
								tone = if n > 0 then "live" else "muted",
								generation = state.generation,
							},
						},
					},
				}
			end
		elseif type(msg) == "table" and msg.reply == "nd-pair" then
			if msg.ok then
				state.pairing = msg.data
			else
				state.error = msg.error or "Failed to load pending devices"
			end
		elseif type(msg) == "table" and msg.reply == "sb-containers" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.containers = msg.data.containers or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "sb-images" then
			if msg.ok and type(msg.data) == "table" then
				state.images = msg.data.images or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "sb-disk" then
			if msg.ok then
				state.disk_usage = msg.data
			end
		elseif type(msg) == "table" and msg.reply == "nd-mutated" then
			if msg.ok then
				state.notice = "Updated nodes & sandboxes"
				return state, load_all()
			else
				state.error = msg.error or "Action failed"
			end
		end
	end,

	view = function(state: State, app: any)
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				align = "center",
				justify = "center",
				ui.text { "Connect to a Moltis daemon to manage nodes and sandboxes.", tone = "muted" },
			}
		end

		local node_cards: { any } = {}
		for _, n in state.nodes do
			local online = n.connected == true or n.online == true
			table.insert(node_cards, ui.row {
				key = n.nodeId or n.id or "",
				class = "page-card",
				align = "center",
				gap = "small",
				ui.icon { name = "server", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { n.displayName or n.name or n.nodeId or n.id, weight = "semibold" },
						ui.row { class = "tag-pill", state = if online then "success" else "warning", ui.text { if online then "Online" else "Offline", size = "small" } },
						n.platform and ui.row { class = "tag-pill", ui.text { n.platform, size = "small" } },
					},
					n.nodeId and ui.text { n.nodeId, size = "small", tone = "muted" },
				},
				n.deviceId and ui.button { "Revoke", small = true, variant = "ghost", msg = { revoke_device = n.deviceId } },
			})
		end

		local pending_pairs: { any } = {}
		local pending = state.pairing or {}
		for _, req in pending do
			table.insert(pending_pairs, ui.row {
				key = req.id or "",
				class = "page-card",
				align = "center",
				gap = "small",
				ui.column {
					grow = true,
					gap = "none",
					ui.text { req.displayName or req.deviceId or req.name or req.id, weight = "semibold" },
					req.platform and ui.text { req.platform, size = "small", tone = "muted" },
				},
				ui.button { "Approve", icon = "check", small = true, variant = "primary", msg = { approve_pair = req.id } },
				ui.button { "Reject", icon = "x", small = true, variant = "outline", msg = { reject_pair = req.id } },
			})
		end

		local container_cards: { any } = {}
		for _, c in state.containers do
			local name = c.name or c.id or ""
			local running = c.state == "running"
			table.insert(container_cards, ui.row {
				key = name,
				class = "page-card",
				align = "center",
				gap = "small",
				ui.icon { name = "box", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { name, weight = "semibold" },
						ui.row { class = "tag-pill", state = if running then "success" else "warning", ui.text { c.state or "stopped", size = "small" } },
						c.backend and ui.row { class = "tag-pill", ui.text { c.backend, size = "small" } },
					},
					c.image and ui.text { c.image, size = "small", tone = "muted" },
				},
				running and ui.button { "Stop", icon = "square", small = true, variant = "outline", msg = { stop_container = name } },
				ui.button { icon = "trash-2", small = true, variant = "ghost", msg = { delete_container = name } },
			})
		end

		local image_cards: { any } = {}
		for _, img in state.images do
			table.insert(image_cards, ui.row {
				key = string.sub(string.gsub("img_" .. tostring(img.tag or img.id or ""), "[^%w_%-]", "_"), 1, 64),
				class = "page-card",
				align = "center",
				gap = "small",
				ui.icon { name = "layers", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.text { img.tag or img.id, weight = "semibold" },
					img.size and ui.text { tostring(img.size), size = "small", tone = "muted" },
				},
			})
		end

		local skin = if state.skin_override == "macos" or state.skin_override == "windows" or state.skin_override == "linux"
			then state.skin_override
			elseif app.window and app.window.platform == "windows" then "windows"
			elseif app.window and app.window.platform == "linux" then "linux"
			else "macos"
		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Nodes & Sandboxes",
				description = "Remote execution nodes, pairing requests, sandbox containers, and cached images.",
				icon = "box",
				color = "#4f46e5",
				gradient = "180deg, #6366f1, #3730a3",
				skin = skin,
				ui.button { "Refresh", icon = "rotate-cw", small = true, variant = "outline", msg = "load" },
			},
			ui.row {
				align = "center",
				settings_tabs {
					selected = state.tab,
					skin = skin,
					options = {
						{ id = "nodes", label = `Nodes ({#state.nodes})`, msg = { tab = "nodes", sync = true } },
						{ id = "containers", label = `Containers ({#state.containers})`, msg = { tab = "containers", sync = true } },
						{ id = "images", label = `Sandbox Images ({#state.images})`, msg = { tab = "images", sync = true } },
					},
				},
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.tab == "nodes" and ui.column {
				gap = "normal",
				#pending_pairs > 0 and ui.column { gap = "small", ui.text { "Pending Pairing Requests", class = "st-section-label" }, table.unpack(pending_pairs) },
				#node_cards > 0 and ui.column { gap = "small", table.unpack(node_cards) }
					or settings_empty {
						icon = "server",
						skin = skin,
						title = if state.loading then "Loading nodes…" else "No companion nodes connected",
						description = "Paired remote execution nodes and pending device requests will appear here.",
					},
			},
			state.tab == "containers" and ui.column {
				gap = "normal",
				ui.row {
					gap = "small",
					if state.confirm_clean then ui.row {
						gap = "small",
						ui.text { "This stops active jobs and removes every managed container.", size = "small", wrap = true },
						ui.button { "Stop and Remove All", small = true, msg = "clean-containers" },
						ui.button { "Cancel", small = true, msg = "cancel-clean" },
					} else ui.button { "Remove All Containers…", icon = "trash-2", small = true, variant = "outline", msg = "ask-clean" },
					ui.button { "Restart Sandbox Daemon", icon = "rotate-cw", small = true, variant = "outline", msg = "restart-sandbox" },
				},
				#container_cards > 0 and ui.column { gap = "small", table.unpack(container_cards) }
					or settings_empty {
						icon = "box",
						skin = skin,
						title = "No active sandbox containers",
						description = "Containers started by Docker or Apple Container for tool sandboxing will appear here.",
					},
			},
			state.tab == "images" and ui.column {
				gap = "normal",
				#image_cards > 0 and ui.row {
					ui.button { "Prune Cached Images", icon = "trash-2", small = true, variant = "outline", msg = "prune-images" },
				},
				#image_cards > 0 and ui.column { gap = "small", table.unpack(image_cards) }
					or settings_empty {
						icon = "layers",
						skin = skin,
						title = "No cached sandbox images found",
						description = "Pre-built sandbox images are cached automatically when agents execute sandboxed commands.",
					},
			},
		}
	end,
}
