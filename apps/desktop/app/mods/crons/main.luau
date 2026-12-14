-- Crons & Heartbeat workspace: manage scheduled cron jobs (cron expressions,
-- interval schedules, one-shot timestamps, agent turns / system events, run
-- history, manual Run Now) and the proactive Heartbeat loop.

local settings_tabs = use "settings-tabs"
local settings_switch = use "settings-switch"
local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	tab: string,
	loading: boolean,
	jobs: { any },
	cron_status: any,
	heartbeat: any,
	heartbeat_runs: { any },
	-- Selected job run history
	runs_job_id: string?,
	job_runs: { any },
	-- Create / Edit Cron Job form
	show_form: boolean,
	editing_id: string?,
	original: any,
	form_at_ms: string,
	form_name: string,
	form_sched_kind: string,
	form_cron_expr: string,
	form_tz: string,
	form_every_secs: string,
	form_payload_kind: string,
	form_message: string,
	form_model: string,
	form_enabled: boolean,
	form_sandbox: boolean,
	-- Heartbeat form
	hb_every: string,
	hb_prompt: string,
	hb_enabled: boolean,
	saving: boolean,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		rpc("cron.status", {}, "cr-status"),
		rpc("cron.list", {}, "cr-list"),
		rpc("heartbeat.status", {}, "hb-status"),
		rpc("heartbeat.runs", { limit = 15 }, "hb-runs"),
	}
end

local function format_schedule(sched: any): string
	if type(sched) ~= "table" then
		return ""
	end
	if sched.kind == "cron" then
		return (sched.expr or "") .. (if sched.tz then ` ({sched.tz})` else "")
	elseif sched.kind == "every" then
		local secs = math.floor((sched.everyMs or sched.every_ms or 0) / 1000)
		return `every {secs}s`
	elseif sched.kind == "at" then
		return `at {tostring(sched.atMs or sched.at_ms or "")}`
	end
	return sched.kind or ""
end

local function initial_state(): State
	return {
		tab = "crons",
		loading = false,
		jobs = {},
		cron_status = nil,
		heartbeat = nil,
		heartbeat_runs = {},
		runs_job_id = nil,
		job_runs = {},
		show_form = false,
		editing_id = nil,
		form_at_ms = "",
		form_name = "",
		form_sched_kind = "cron",
		form_cron_expr = "0 9 * * *",
		form_tz = "",
		form_every_secs = "3600",
		form_payload_kind = "agentTurn",
		form_message = "",
		form_model = "",
		form_enabled = true,
		form_sandbox = false,
		hb_every = "30m",
		hb_prompt = "",
		hb_enabled = false,
		saving = false,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Crons & Heartbeat",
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
			if msg.value and msg.value.connected and state.cron_status == nil and not state.loading then
				state.loading = true
				return state, load_all()
			end
		elseif type(msg) == "table" and msg.tab then
			state.tab = msg.tab
			state.notice = nil
			state.error = nil
			if msg.sync then
				return state, { { to = "settings-window", msg = { sync_location = { page = "crons", tab = state.tab } } } }
			end
		elseif msg == "new-job" then
			state.tab = "crons"
			state.show_form = true
			state.editing_id = nil
			state.original = nil
			state.form_at_ms = ""
			state.form_name = ""
			state.form_sched_kind = "cron"
			state.form_cron_expr = "0 9 * * *"
			state.form_tz = ""
			state.form_every_secs = "3600"
			state.form_payload_kind = "agentTurn"
			state.form_message = ""
			state.form_model = ""
			state.form_enabled = true
			state.form_sandbox = false
		elseif type(msg) == "table" and msg.edit_job then
			local j = msg.edit_job
			state.show_form = true
			state.editing_id = j.id
			state.original = j
			state.form_name = j.name or ""
			state.form_enabled = j.enabled ~= false
			state.form_sandbox = type(j.sandbox) == "table" and j.sandbox.enabled == true
			if type(j.schedule) == "table" then
				state.form_sched_kind = j.schedule.kind or "cron"
				state.form_cron_expr = j.schedule.expr or ""
				state.form_tz = j.schedule.tz or ""
				state.form_at_ms = tostring(j.schedule.at_ms or "")
				local ms = j.schedule.every_ms or j.schedule.everyMs
				if ms then
					state.form_every_secs = tostring(ms / 1000)
				end
			end
			if type(j.payload) == "table" then
				state.form_payload_kind = j.payload.kind or "agentTurn"
				state.form_message = j.payload.message or j.payload.text or ""
				state.form_model = j.payload.model or ""
			end
		elseif msg == "cancel-form" then
			state.show_form = false
			state.editing_id = nil
		elseif type(msg) == "table" and msg.sched_kind then
			state.form_sched_kind = msg.sched_kind
		elseif type(msg) == "table" and msg.payload_kind then
			state.form_payload_kind = msg.payload_kind
		elseif type(msg) == "table" and msg.msg == "form-name" then
			state.form_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-expr" then
			state.form_cron_expr = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-tz" then
			state.form_tz = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-at" then
			state.form_at_ms = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-every" then
			state.form_every_secs = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-message" then
			state.form_message = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-model" then
			state.form_model = msg.value or ""
		elseif msg == "toggle-enabled" then
			state.form_enabled = not state.form_enabled
		elseif msg == "toggle-sandbox" then
			state.form_sandbox = not state.form_sandbox
		elseif msg == "save-job" then
			if state.form_name == "" or state.form_message == "" then
				state.error = "Job name and prompt/message are required"
				return state
			end
			local original = state.original or {}
			local schedule = if original.schedule and original.schedule.kind == state.form_sched_kind then table.clone(original.schedule) else {}
			schedule.kind = state.form_sched_kind
			if schedule.kind == "every" then
				local secs = tonumber(state.form_every_secs)
				if not secs or secs <= 0 then
					state.error = "Interval must be a positive number of seconds"
					return state
				end
				schedule.every_ms = math.max(1, math.round(secs * 1000))
			elseif schedule.kind == "at" then
				local at_ms = tonumber(state.form_at_ms)
				if not at_ms or at_ms < 1 or at_ms % 1 ~= 0 then
					state.error = "Enter a positive Unix timestamp in milliseconds"
					return state
				end
				schedule.at_ms = at_ms
			else
				schedule.expr = state.form_cron_expr
				schedule.tz = if state.form_tz ~= "" then state.form_tz else nil
			end
			local same_kind = original.payload and original.payload.kind == state.form_payload_kind
			local payload = if same_kind then table.clone(original.payload) else {}
			payload.kind = state.form_payload_kind
			if payload.kind == "systemEvent" then
				payload.text = state.form_message
			else
				payload.message = state.form_message
				payload.model = if state.form_model ~= "" then state.form_model else nil
			end
			local sandbox = table.clone(original.sandbox or {})
			sandbox.enabled = state.form_sandbox
			local fields = {
				name = state.form_name,
				schedule = schedule,
				payload = payload,
				sessionTarget = if payload.kind == "systemEvent" then "main" elseif same_kind then original.sessionTarget or "isolated" else "isolated",
				enabled = state.form_enabled,
				sandbox = sandbox,
			}
			state.saving = true
			state.error = nil
			local method = if state.editing_id then "cron.update" else "cron.add"
			local params = if state.editing_id then { id = state.editing_id, patch = fields } else fields
			return state, { rpc(method, params, "cr-saved") }
		elseif type(msg) == "table" and msg.toggle_job then
			return state, { rpc("cron.update", { id = msg.toggle_job, patch = { enabled = msg.enabled } }, "cr-mutated") }
		elseif type(msg) == "table" and msg.run_job then
			return state, { rpc("cron.run", { id = msg.run_job, force = true }, "cr-ran") }
		elseif type(msg) == "table" and msg.remove_job then
			return state, { rpc("cron.remove", { id = msg.remove_job }, "cr-mutated") }
		elseif type(msg) == "table" and msg.view_runs then
			if state.runs_job_id == msg.view_runs then
				state.runs_job_id = nil
				state.job_runs = {}
			else
				state.runs_job_id = msg.view_runs
				state.job_runs = {}
				return state, { rpc("cron.runs", { id = msg.view_runs }, "cr-runs") }
			end
		elseif type(msg) == "table" and msg.msg == "hb-every" then
			state.hb_every = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "hb-prompt" then
			state.hb_prompt = msg.value or ""
		elseif msg == "hb-toggle" then
			state.hb_enabled = not state.hb_enabled
		elseif msg == "hb-save" then
			state.saving = true
			return state, {
				rpc("heartbeat.update", {
					enabled = state.hb_enabled,
					every = state.hb_every,
					prompt = if state.hb_prompt ~= "" then state.hb_prompt else nil,
				}, "hb-saved"),
			}
		elseif msg == "hb-run" then
			return state, { rpc("heartbeat.run", {}, "cr-ran") }
		elseif type(msg) == "table" and msg.reply == "cr-status" then
			state.loading = false
			if msg.ok then
				state.cron_status = msg.data
			end
		elseif type(msg) == "table" and msg.reply == "cr-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.jobs = msg.data.jobs or msg.data
				local on = 0
				for _, j in state.jobs do
					if type(j) == "table" and j.enabled ~= false then
						on += 1
					end
				end
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "crons",
								active = on > 0,
								badge = if on > 0 then `{on} on` else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load cron jobs"
			end
		elseif type(msg) == "table" and msg.reply == "hb-status" then
			if msg.ok and type(msg.data) == "table" then
				state.heartbeat = msg.data
				local cfg = msg.data.config or msg.data
				state.hb_enabled = cfg.enabled == true
				if type(cfg.every) == "string" then
					state.hb_every = cfg.every
				end
				if type(cfg.prompt) == "string" then
					state.hb_prompt = cfg.prompt
				end
			end
		elseif type(msg) == "table" and msg.reply == "hb-runs" then
			if msg.ok and type(msg.data) == "table" then
				state.heartbeat_runs = msg.data.runs or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "cr-saved" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.editing_id = nil
				state.notice = "Cron job saved"
				return state, load_all()
			else
				state.error = msg.error or "Failed to save cron job"
			end
		elseif type(msg) == "table" and msg.reply == "hb-saved" then
			state.saving = false
			if msg.ok then
				state.notice = "Heartbeat settings saved"
				return state, load_all()
			else
				state.error = msg.error or "Failed to save heartbeat"
			end
		elseif type(msg) == "table" and msg.reply == "cr-ran" then
			if msg.ok then
				state.notice = "Triggered run"
				return state, load_all()
			else
				state.error = msg.error or "Failed to trigger run"
			end
		elseif type(msg) == "table" and msg.reply == "cr-mutated" then
			if msg.ok then
				state.notice = "Schedule updated"
				return state, load_all()
			else
				state.error = msg.error or "Update failed"
			end
		elseif type(msg) == "table" and msg.reply == "cr-runs" then
			if msg.ok and type(msg.data) == "table" then
				state.job_runs = msg.data.runs or msg.data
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
				ui.text { "Connect to a Moltis daemon to manage crons and heartbeat.", tone = "muted" },
			}
		end

		local job_cards: { any } = {}
		for _, job in state.jobs do
			local enabled = job.enabled ~= false
			local showing_runs = state.runs_job_id == job.id
			local run_rows: { any } = {}
			if showing_runs then
				for _, r in state.job_runs do
					table.insert(run_rows, ui.row {
						key = tostring(r.id or r.startedAtMs or r.started_at or ""),
						class = "code-box",
						align = "center",
						gap = "small",
						ui.row {
							class = "tag-pill",
							state = if r.status == "ok" or r.status == "succeeded" then "success" else "danger",
							ui.text { r.status or "run", size = "small" },
						},
						ui.text { r.summary or r.error or "Completed", size = "small", wrap = true },
					})
				end
			end
			table.insert(job_cards, ui.column {
				key = job.id or job.name,
				class = "page-card",
				gap = "small",
				ui.row {
					align = "center",
					gap = "small",
					ui.icon { name = "clock", size = "normal" },
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { job.name or job.id, weight = "semibold" },
							ui.row { class = "tag-pill", state = if enabled then "success" else "warning", ui.text { if enabled then "Enabled" else "Paused", size = "small" } },
							ui.row { class = "tag-pill", ui.text { format_schedule(job.schedule), size = "small" } },
						},
						type(job.payload) == "table" and ui.text { job.payload.message or job.payload.text or "", size = "small", tone = "muted", truncate = true },
					},
					ui.button { "Run", icon = "play", small = true, variant = "outline", msg = { run_job = job.id } },
					ui.button { if showing_runs then "Hide Runs" else "Runs", icon = "history", small = true, variant = "ghost", msg = { view_runs = job.id } },
					ui.button { "Edit", icon = "pencil", small = true, variant = "ghost", msg = { edit_job = job } },
					ui.button { if enabled then "Pause" else "Enable", small = true, variant = "ghost", msg = { toggle_job = job.id, enabled = not enabled } },
					ui.button { icon = "trash-2", small = true, variant = "ghost", msg = { remove_job = job.id } },
				},
				showing_runs and #run_rows > 0 and ui.column { gap = "small", table.unpack(run_rows) },
				showing_runs and #run_rows == 0 and ui.text { "No runs recorded yet.", size = "small", tone = "muted" },
			})
		end

		local hb_rows: { any } = {}
		for _, r in state.heartbeat_runs do
			table.insert(hb_rows, ui.row {
				key = tostring(r.id or r.startedAtMs or r.started_at or ""),
				class = "page-card",
				align = "center",
				gap = "small",
				ui.row {
					class = "tag-pill",
					state = if r.status == "ok" or r.status == "succeeded" then "success" else "warning",
					ui.text { r.status or "run", size = "small" },
				},
				ui.text { r.summary or r.output or r.error or "Heartbeat tick", size = "small", wrap = true },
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
				title = "Crons & Heartbeat",
				description = "Scheduled agent turns, system events, and proactive periodic heartbeat checks.",
				icon = "clock",
				color = "#ea580c",
				gradient = "180deg, #fb923c, #c2410c",
				skin = skin,
				ui.button { "New Cron Job", icon = "plus", small = true, variant = "primary", msg = "new-job" },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			ui.row {
				align = "center",
				settings_tabs {
					selected = state.tab,
					skin = skin,
					options = {
						{ id = "crons", label = `Cron Jobs ({#state.jobs})`, msg = { tab = "crons", sync = true } },
						{ id = "heartbeat", label = "Heartbeat", msg = { tab = "heartbeat", sync = true } },
					},
				},
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.tab == "crons" and ui.column {
				gap = "normal",
				state.show_form and ui.column {
					class = "page-form",
					ui.text { if state.editing_id then "Edit Cron Job" else "Create Cron Job", weight = "semibold" },
					ui.input { id = "cr-name", value = state.form_name, placeholder = "Job name (e.g. Morning Briefing)", change = "form-name" },
					ui.row {
						gap = "small",
						ui.button { "Cron Expression", small = true, variant = if state.form_sched_kind == "cron" then "primary" else "outline", msg = { sched_kind = "cron" } },
						ui.button { "One-shot", small = true, variant = if state.form_sched_kind == "at" then "primary" else "outline", msg = { sched_kind = "at" } },
						ui.button { "Interval (seconds)", small = true, variant = if state.form_sched_kind == "every" then "primary" else "outline", msg = { sched_kind = "every" } },
						ui.button { "Agent Turn", small = true, variant = if state.form_payload_kind == "agentTurn" then "primary" else "outline", msg = { payload_kind = "agentTurn" } },
						ui.button { "System Event", small = true, variant = if state.form_payload_kind == "systemEvent" then "primary" else "outline", msg = { payload_kind = "systemEvent" } },
					},
					state.form_sched_kind == "cron" and ui.row {
						gap = "small",
						ui.input { id = "cr-expr", value = state.form_cron_expr, placeholder = "0 9 * * *", change = "form-expr", grow = true },
						ui.input { id = "cr-tz", value = state.form_tz, placeholder = "Timezone (optional, e.g. America/Los_Angeles)", change = "form-tz", width = 260 },
					} or (state.form_sched_kind == "at" and ui.input { id = "cr-at", value = state.form_at_ms, placeholder = "Unix timestamp (milliseconds)", change = "form-at" }) or ui.input { id = "cr-every", value = state.form_every_secs, placeholder = "Every N seconds (e.g. 3600)", change = "form-every" },
					ui.input {
						id = "cr-msg",
						value = state.form_message,
						placeholder = "Prompt or event text to execute…",
						multiline = true,
						rows = 3,
						change = "form-message",
					},
					ui.row {
						gap = "small",
						align = "center",
						ui.input { id = "cr-model", value = state.form_model, placeholder = "Model override (optional)", change = "form-model", grow = true },
						ui.button { if state.form_enabled then "Enabled" else "Paused", small = true, variant = "outline", msg = "toggle-enabled" },
						ui.button { if state.form_sandbox then "Sandbox: On" else "Sandbox: Off", small = true, variant = "outline", msg = "toggle-sandbox" },
					},
					ui.row {
						gap = "small",
						ui.button { if state.saving then "Saving…" else "Save Job", icon = "check", variant = "primary", disabled = state.saving, msg = "save-job" },
						ui.button { "Cancel", variant = "outline", msg = "cancel-form" },
					},
				},
				#job_cards > 0 and ui.column { gap = "small", table.unpack(job_cards) }
					or settings_empty {
						icon = "clock",
						skin = skin,
						title = if state.loading then "Loading cron jobs…" else "No scheduled jobs yet",
						description = "Create a cron job to run recurring agent turns or system events on a schedule.",
					},
			},
			state.tab == "heartbeat" and ui.column {
				gap = "normal",
				settings_group {
					title = "Heartbeat Loop",
					skin = skin,
					action = ui.button { "Run Heartbeat Now", icon = "play", small = true, variant = "outline", msg = "hb-run" },
					settings_item {
						title = "Enable Proactive Heartbeat",
						description = "Periodically wake the assistant to check HEARTBEAT.md tasks.",
						settings_switch { on = state.hb_enabled, skin = skin, msg = "hb-toggle" },
					},
					settings_item {
						title = "Check Interval",
						description = "How often the heartbeat loop fires (e.g. 30m, 1h).",
						ui.input { id = "hb-every", value = state.hb_every, placeholder = "30m", change = "hb-every", width = 160 },
					},
					settings_item {
						title = "Custom Prompt",
						description = "Optional prompt override (defaults to HEARTBEAT.md when empty).",
						stacked = true,
						ui.input {
							id = "hb-prompt",
							value = state.hb_prompt,
							placeholder = "Custom heartbeat prompt (optional; defaults to HEARTBEAT.md)",
							multiline = true,
							rows = 4,
							change = "hb-prompt",
							grow = true,
						},
					},
					settings_item {
						title = "Save Configuration",
						description = "Apply heartbeat schedule and prompt on the daemon.",
						ui.button { if state.saving then "Saving…" else "Save Heartbeat", icon = "check", small = true, variant = "primary", disabled = state.saving, msg = "hb-save" },
					},
				},
				#hb_rows > 0 and ui.column {
					gap = "small",
					ui.text { `Recent Heartbeat Runs ({#state.heartbeat_runs})`, class = "st-section-label" },
					table.unpack(hb_rows),
				} or settings_empty {
					icon = "clock",
					skin = skin,
					title = "No heartbeat runs recorded yet",
					description = "Enable the heartbeat loop above or click Run Heartbeat Now to trigger a check.",
				},
			},
		}
	end,
}
