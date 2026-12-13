-- Management pages share a native window and the running chat's provider.
local settings_nav = use "settings-nav"
local approval_banner = use "approval-banner"

local NAV_ITEMS: { { id: string, label: string, icon: string } } = {
	{ id = "agents", label = "Agents", icon = "bot" },
	{ id = "projects", label = "Projects", icon = "folder-git-2" },
	{ id = "skills", label = "Skills", icon = "sparkles" },
	{ id = "mcp", label = "MCP Servers", icon = "plug" },
}

local INTEGRATIONS_NAV: { { id: string, label: string, icon: string } } = {
	{ id = "channels", label = "Channels", icon = "radio" },
	{ id = "providers", label = "AI Providers", icon = "layers" },
	{ id = "crons", label = "Crons & Heartbeat", icon = "clock" },
	{ id = "connectors", label = "Connectors", icon = "cable" },
	{ id = "webhooks", label = "Webhooks", icon = "webhook" },
	{ id = "hooks", label = "Hooks", icon = "wrench" },
}

local SYSTEM_NAV: { { id: string, label: string, icon: string } } = {
	{ id = "monitoring", label = "Monitoring", icon = "activity" },
	{ id = "logs", label = "Logs", icon = "scroll-text" },
	{ id = "audit", label = "Network Audit", icon = "shield-check" },
	{ id = "nodes", label = "Nodes & Sandboxes", icon = "box" },
	{ id = "servers", label = "Servers & Connection", icon = "server" },
}

local groups = {
	{ title = "Preferences", items = { { id = "settings", label = "General", icon = "settings" } } },
	{ title = "Workspace", items = NAV_ITEMS },
	{ title = "Automation & Integrations", items = INTEGRATIONS_NAV },
	{ title = "System", items = SYSTEM_NAV },
}

return mod {
	title = "Settings",
	subscribe = { "app/window" },
	window = { size = { width = 1100, height = 760 }, min_size = { width = 780, height = 460 } },

	init = function()
		return { page = "settings", window_revision = 0 }
	end,

	update = function(state, msg)
		if type(msg) ~= "table" then return end
		if msg.topic == "app/window" then
			state.window_revision += 1
			return state
		end
		-- Focus and size changes reach the page before its props update.
		-- Opening or closing a mod window rehomes the page after redraw,
		-- so only a change of window context reports the new revision.
		if msg.page_window == state.window_revision and (state.page == "channels" or state.page == "servers") then
			return state, { { to = state.page, msg = "leave-workspace" } }
		end
		if msg.review_session then
			return state, {
				{ to = "provider:moltis", msg = { select_session = msg.review_session, expected_generation = msg.generation } },
				{ to = "shell", msg = { page = "chat" } },
			}
		end
		local page = if msg.page == "remote" then "settings" else msg.page
		for _, group in groups do
			for _, item in group.items do
				if item.id == page then
					local effects = {}
					if state.page ~= page and (state.page == "channels" or state.page == "servers") then
						table.insert(effects, { to = state.page, msg = "leave-workspace" })
					end
					state.page = page
					if page ~= "servers" then
						table.insert(effects, { to = page, msg = if msg.page == "remote" then { section = "remote" } else "load" })
						if page == "projects" and msg.create then
							table.insert(effects, { to = page, msg = "new-project" })
						end
					end
					return state, effects
				end
			end
		end
	end,

	view = function(state, app)
		local approvals = (app.moltis and app.moltis.approvals) or {}
		local first_approval = approvals[1]
		return ui.column {
			grow = true,
			first_approval and approval_banner {
				count = #approvals,
				command = first_approval.command,
				deny = { answer = first_approval.sessionKey or "main", permission = first_approval.requestId, option = "denied", expected_generation = app.moltis.generation },
				to = "provider:moltis",
				open = { review_session = first_approval.sessionKey or app.moltis.selected_session or "main", generation = app.moltis.generation },
				open_to = "settings-window",
			},
			ui.row {
				grow = true,
				gap = "none",
				settings_nav { groups = groups, selected = state.page, event = "page", scroll = true },
				ui.column {
					grow = true,
					class = "moltis-main-pane",
					ui.mount {
						"settings-page",
						id = "content",
						props = { page = state.page, window_revision = state.window_revision },
					},
				},
			},
			ui.row { height = 26, shrink = false, ui.mount "status" },
		}
	end,
}
