-- Connectors workspace: manage CalDAV, Gmail, Himalaya and other data
-- connectors, their accounts, synced datasets, and recent sync runs.

local settings_tabs = use "settings-tabs"
local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	tab: string,
	loading: boolean,
	available: { any },
	accounts: { any },
	datasets: { any },
	runs: { any },
	run_dataset: string?,
	show_form: boolean,
	form_kind: string,
	form_label: string,
	form_json: string,
	saving: boolean,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		rpc("connectors.available", {}, "conn-avail"),
		rpc("connectors.accounts.list", {}, "conn-accts"),
		rpc("connectors.datasets.list", {}, "conn-ds"),
	}
end

local function initial_state(): State
	return {
		tab = "accounts",
		loading = false,
		available = {},
		accounts = {},
		datasets = {},
		runs = {},
		show_form = false,
		form_kind = "caldav",
		form_label = "",
		form_json = "{}",
		saving = false,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Connectors",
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
			if msg.value and msg.value.connected and #state.available == 0 and not state.loading then
				state.loading = true
				return state, load_all()
			end
		elseif type(msg) == "table" and msg.tab then
			state.tab = msg.tab
			if msg.sync then
				return state, { { to = "settings-window", msg = { sync_location = { page = "connectors", tab = state.tab } } } }
			end
		elseif msg == "toggle-form" then
			state.show_form = not state.show_form
			state.error = nil
		elseif type(msg) == "table" and msg.pick_kind then
			state.form_kind = msg.pick_kind
		elseif type(msg) == "table" and msg.msg == "form-label" then
			state.form_label = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-json" then
			state.form_json = msg.value or ""
		elseif msg == "add-account" then
			state.saving = true
			state.error = nil
			return state, {
				{
					to = "provider:moltis",
					msg = {
						rpc = "connectors.accounts.add",
						params = {
							kind = state.form_kind,
							name = if state.form_label ~= "" then state.form_label else state.form_kind,
							enabled = true,
						},
						json_params = state.form_json,
						id = "conn-added",
					},
				},
			}
		elseif type(msg) == "table" and msg.test_account then
			return state, { rpc("connectors.accounts.test", { id = msg.test_account }, "conn-tested") }
		elseif type(msg) == "table" and msg.remove_account then
			return state, { rpc("connectors.accounts.remove", { id = msg.remove_account }, "conn-mutated") }
		elseif type(msg) == "table" and msg.view_runs then
			state.run_dataset = msg.view_runs
			state.runs = {}
			return state, { rpc("connectors.runs.list", { datasetId = msg.view_runs, limit = 25 }, "conn-runs:" .. msg.view_runs) }
		elseif type(msg) == "table" and msg.sync_dataset then
			return state, { rpc("connectors.datasets.sync", { id = msg.sync_dataset }, "conn-mutated") }
		elseif type(msg) == "table" and msg.remove_dataset then
			return state, { rpc("connectors.datasets.remove", { id = msg.remove_dataset }, "conn-mutated") }
		elseif type(msg) == "table" and msg.reply == "conn-avail" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.available = msg.data.connectors or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "conn-accts" then
			if msg.ok and type(msg.data) == "table" then
				state.accounts = msg.data.accounts or msg.data
				local n = #state.accounts
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "connectors",
								active = n > 0,
								badge = if n > 0 then tostring(n) else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			end
		elseif type(msg) == "table" and msg.reply == "conn-ds" then
			if msg.ok and type(msg.data) == "table" then
				state.datasets = msg.data.datasets or {}
				local selected = state.datasets[1]
				for _, dataset in state.datasets do
					if dataset.id == state.run_dataset then selected = dataset end
				end
				state.run_dataset = selected and selected.id
				state.runs = {}
				if selected then
					return state, { rpc("connectors.runs.list", { datasetId = selected.id, limit = 25 }, "conn-runs:" .. selected.id) }
				end
			else
				state.error = msg.error or "Failed to load datasets"
			end
		elseif type(msg) == "table" and state.run_dataset and msg.reply == "conn-runs:" .. state.run_dataset then
			if msg.ok and type(msg.data) == "table" then
				state.runs = msg.data.runs or {}
			else
				state.error = msg.error or "Failed to load sync runs"
			end
		elseif type(msg) == "table" and msg.reply == "conn-added" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.form_label = ""
				state.form_json = "{}"
				state.notice = "Connector account added"
				return state, load_all()
			else
				state.error = msg.error or "Failed to add account"
			end
		elseif type(msg) == "table" and msg.reply == "conn-tested" then
			if msg.ok then
				state.notice = "Connection test succeeded"
			else
				state.error = msg.error or "Connection test failed"
			end
		elseif type(msg) == "table" and msg.reply == "conn-mutated" then
			if msg.ok then
				state.notice = "Connectors updated"
				return state, load_all()
			else
				state.error = msg.error or "Connector action failed"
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
				ui.text { "Connect to a Moltis daemon to manage connectors.", tone = "muted" },
			}
		end

		local kind_chips: { any } = {}
		local kinds = if #state.available > 0 then state.available else { { id = "caldav", name = "CalDAV" }, { id = "gmail", name = "Gmail" }, { id = "himalaya", name = "Himalaya" } }
		for _, k in kinds do
			local id = k.id or k.kind or k.name or ""
			table.insert(kind_chips, ui.button { k.displayName or k.name or id, small = true, variant = if state.form_kind == id then "primary" else "outline", msg = { pick_kind = id } })
		end

		local body: { any } = {}
		if state.tab == "datasets" then
			for _, ds in state.datasets do
				table.insert(body, ui.row {
					key = ds.id or "",
					class = "page-card",
					align = "center",
					gap = "small",
					ui.column {
						grow = true,
						gap = "none",
						ui.text { ds.name or ds.label or ds.id, weight = "semibold" },
						ui.text { ds.status or ds.kind or "", size = "small", tone = "muted" },
					},
					ui.button { "Sync Now", icon = "refresh-cw", small = true, variant = "outline", msg = { sync_dataset = ds.id } },
					ui.button { icon = "trash-2", small = true, variant = "ghost", msg = { remove_dataset = ds.id } },
				})
			end
		elseif state.tab == "runs" then
			for _, dataset in state.datasets do
				table.insert(body, ui.button { dataset.name or dataset.id, small = true, variant = if dataset.id == state.run_dataset then "primary" else "outline", msg = { view_runs = dataset.id } })
			end
			for _, r in state.runs do
				table.insert(body, ui.row {
					key = r.id or tostring(r.started_at or ""),
					class = "page-card",
					align = "center",
					gap = "small",
					ui.column {
						grow = true,
						gap = "none",
						ui.text { r.dataset_id or r.id or "Sync run", weight = "medium" },
						r.error and ui.text { r.error, size = "small", tone = "danger", wrap = true },
					},
					ui.row {
						class = "tag-pill",
						state = if r.status == "succeeded" or r.status == "ok" then "success" elseif r.status == "failed" then "danger" else "warning",
						ui.text { r.status or "unknown", size = "small" },
					},
				})
			end
		else
			for _, acct in state.accounts do
				table.insert(body, ui.row {
					key = acct.id or "",
					class = "page-card",
					align = "center",
					gap = "small",
					ui.icon { name = "cable", size = "normal" },
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { acct.label or acct.name or acct.id, weight = "semibold" },
							acct.kind and ui.row { class = "tag-pill", ui.text { acct.kind, size = "small" } },
						},
						acct.status and ui.text { acct.status, size = "small", tone = "muted" },
					},
					ui.button { "Test", small = true, variant = "outline", msg = { test_account = acct.id } },
					ui.button { icon = "trash-2", small = true, variant = "ghost", msg = { remove_account = acct.id } },
				})
			end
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
				title = "Connectors",
				description = "External data accounts (CalDAV, Gmail, Himalaya), synced datasets, and sync runs.",
				icon = "cable",
				color = "#0284c7",
				gradient = "180deg, #38bdf8, #0369a1",
				skin = skin,
				ui.button { if state.show_form then "Close Form" else "Add Account", icon = "plus", small = true, variant = "primary", msg = "toggle-form" },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			ui.row {
				align = "center",
				settings_tabs {
					selected = state.tab,
					skin = skin,
					options = {
						{ id = "accounts", label = `Accounts ({#state.accounts})`, msg = { tab = "accounts", sync = true } },
						{ id = "datasets", label = `Datasets ({#state.datasets})`, msg = { tab = "datasets", sync = true } },
						{ id = "runs", label = `Sync Runs ({#state.runs})`, msg = { tab = "runs", sync = true } },
					},
				},
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and ui.column {
				class = "page-form",
				ui.text { "Add Connector Account", weight = "semibold" },
				ui.row { gap = "small", wrap = true, table.unpack(kind_chips) },
				ui.input { id = "conn-label", value = state.form_label, placeholder = "Account label (e.g. Work Calendar)", change = "form-label" },
				ui.input {
					id = "conn-json",
					value = state.form_json,
					placeholder = '{"serverUrl": "...", "username": "...", "password": "..."}',
					multiline = true,
					rows = 4,
					change = "form-json",
				},
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Saving…" else "Save Account", icon = "check", variant = "primary", disabled = state.saving, msg = "add-account" },
					ui.button { "Cancel", variant = "outline", msg = "toggle-form" },
				},
			},
			#body > 0 and ui.column { gap = "small", table.unpack(body) }
				or settings_empty {
					icon = "cable",
					skin = skin,
					title = if state.loading then "Loading connectors…" else "Nothing configured in this tab yet",
					description = "Add a CalDAV, Gmail, or Himalaya connector account to start syncing data.",
				},
		}
	end,
}
