-- System integration mod: keeps the macOS Dock badge synced with pending
-- command approvals (`app:dock`) and maintains a macOS menu bar status item
-- (`app:status-item`) showing live Moltis daemon connection & quick actions.

type State = {
	last_badge: string,
	last_tray_key: string,
}

local function status_item_msg(m: any): any
	local connected = m and m.connected == true
	local server_name = (m and m.active_server and m.active_server.name) or "No Server"
	local approvals = (m and m.approvals_count) or 0
	local is_local = m and m.active_server and m.active_server.is_local == true
	local status_label = if connected then `Connected · {server_name}` else `Disconnected · {server_name}`

	local items: { any } = {
		{ label = status_label, enabled = false },
	}
	if approvals > 0 then
		table.insert(items, {
			label = `{approvals} Pending Approval{if approvals == 1 then "" else "s"}…`,
			to = "shell",
			msg = { page = "chat" },
		})
	end
	table.insert(items, "-")
	table.insert(items, { label = "New Chat", to = "tray", msg = "new_chat" })
	table.insert(items, { label = "Command Palette…", to = "palette", msg = "open" })
	table.insert(items, { label = "Servers & Connection…", to = "shell", msg = { page = "servers" } })
	table.insert(items, { label = "Settings…", to = "shell", msg = { page = "settings" } })
	if is_local then
		table.insert(items, "-")
		table.insert(items, { label = "Restart Background Daemon", to = "tray", msg = "restart_daemon" })
	end

	return {
		symbol = if approvals > 0 then "exclamationmark.shield" elseif connected then "bubble.left.and.bubble.right" else "bolt.slash",
		title = if approvals > 0 then tostring(approvals) else nil,
		tooltip = `Moltis — {status_label}`,
		items = items,
	}
end

return mod {
	title = "Tray & Dock",
	subscribe = { "provider/moltis" },

	init = function()
		local state: State = { last_badge = "", last_tray_key = "" }
		return state, {
			{ to = "app:status-item", msg = status_item_msg(nil) },
		}
	end,

	update = function(state: State, msg: any)
		if msg == "new_chat" then
			return state, {
				{ to = "shell", msg = { page = "chat" } },
				{ to = "provider:moltis", msg = { new_session = true } },
			}
		elseif msg == "restart_daemon" then
			return state, {
				{ to = "provider:moltis", msg = { restart_local_daemon = true } },
			}
		elseif type(msg) == "table" and msg.topic == "provider/moltis" then
			local m = msg.value
			local sends: { any } = {}
			local approvals = (m and m.approvals_count) or 0
			local badge = if approvals > 0 then tostring(approvals) else ""
			if badge ~= state.last_badge then
				state.last_badge = badge
				table.insert(sends, {
					to = "app:dock",
					msg = { badge = if badge ~= "" then badge else false },
				})
			end
			local connected = m and m.connected == true
			local server_name = (m and m.active_server and m.active_server.name) or ""
			local is_local = m and m.active_server and m.active_server.is_local == true
			local tray_key = `{tostring(connected)}:{server_name}:{approvals}:{tostring(is_local)}`
			if tray_key ~= state.last_tray_key then
				state.last_tray_key = tray_key
				table.insert(sends, {
					to = "app:status-item",
					msg = status_item_msg(m),
				})
			end
			if #sends > 0 then
				return state, sends
			end
		end
	end,

	view = function()
		return ui.column { height = 0 }
	end,
}
