-- Bottom status bar: live daemon connection state, address, version, active
-- model, context usage, and pending exec approvals count.

return mod {
	title = "Status bar",

	styles = {
		[".st"] = {
			background = "chrome",
			border = "top",
			border_color = "border",
			padding = { 0, 12 },
			gap = 12,
			color = "muted-foreground",
		},
		[".st-pill"] = {
			background = "warning/15",
			color = "warning",
			radius = 999,
			padding = { 1, 8 },
			gap = 4,
		},
	},

	init = function()
		return {}
	end,

	update = function(state)
		return state
	end,

	view = function(_state, app: any)
		local m = app.moltis
		local connected = m and m.connected == true
		local phase = m and m.phase
		local phase_kind = phase and phase.kind or "connecting"
		local is_starting = phase_kind == "local_not_running" and phase and phase.starting == true
		local dot_state = if connected
			then "connected"
			elseif phase_kind == "connecting" or phase_kind == "reconnecting" or is_starting then "connecting"
			else "offline"

		local phase_label = if connected
			then (if m and m.demo then "Demo Mode" else "Connected")
			elseif is_starting then "Starting…"
			elseif phase_kind == "local_not_running" then "Daemon stopped"
			elseif phase_kind == "onboarding" then "Setup"
			elseif phase_kind == "needs_login" then "Sign in required"
			elseif phase_kind == "untrusted_cert" then "Verify certificate"
			elseif phase_kind == "connecting" then "Connecting…"
			elseif phase_kind == "reconnecting" then "Reconnecting…"
			else phase_kind

		local raw_addr = m and m.active_server and m.active_server.address or "Not connected"
		local server_addr = if string.match(raw_addr, ":0$") then "Not configured yet" else raw_addr
		local version = m and m.daemon_version
		local active_model = m and m.active_model
		local usage = m and m.active_chat and m.active_chat.view and m.active_chat.view.usage
		local approvals = (m and m.approvals_count) or 0

		return ui.row {
			class = "st",
			grow = true,
			height = 26,
			align = "center",
			ui.row {
				align = "center",
				gap = "small",
				ui.column { class = "conn-dot", state = dot_state, width = 6, height = 6, shrink = false },
				ui.text {
					phase_label,
					size = "small",
				},
			},
			ui.text { server_addr, size = "small", tone = "muted", truncate = true },
			version and ui.text { "v" .. version, size = "small", tone = "muted" },
			ui.spacer(),
			approvals > 0 and ui.row {
				class = "st-pill",
				align = "center",
				to = "shell",
				msg = { page = "chat" },
				ui.icon { name = "shield-alert", size = "small" },
				ui.text { `{approvals} approval{if approvals == 1 then "" else "s"}`, size = "small", weight = "medium" },
			},
			active_model and ui.text { active_model, size = "small", tone = "muted" },
			usage and ui.text { usage.text, size = "small", tone = "muted" },
		}
	end,
}
