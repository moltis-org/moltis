-- Skills workspace: manage installed & bundled skills, toggle bundled
-- categories, inspect skill Markdown docs, manage skill git repositories,
-- run security scans, and search/install skills from ClawHub.

local markdown = use "markdown"
local settings_tabs = use "settings-tabs"
local settings_hero = use "settings-hero"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	tab: string,
	loading: boolean,
	filter: string,
	skills: { any },
	repos: { any },
	categories: { any },
	selected_detail: any,
	-- Repo install
	install_source: string,
	installing: boolean,
	-- ClawHub search
	clawhub_query: string,
	clawhub_searching: boolean,
	clawhub_results: { any },
	-- Security scan
	scanning: boolean,
	scan_summary: string?,
	notice: string?,
	error: string?,
}

local function report_text(value: any, indent: string): string
	if type(value) ~= "table" then return tostring(value) end
	local rows = {}
	for key, item in value do
		local nested = type(item) == "table" and next(item) ~= nil
		table.insert(rows, indent .. tostring(key) .. ": " .. (if nested then "\n" else "") .. report_text(item, indent .. "  "))
	end
	table.sort(rows)
	return if #rows == 0 then "{}" else table.concat(rows, "\n")
end

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		{ to = "provider:moltis", msg = { http = { method = "GET", path = "/api/skills" }, id = "sk-api" } },
		rpc("skills.repos.list", {}, "sk-repos"),
		rpc("skills.bundled.categories", {}, "sk-cats"),
	}
end

local function matches_filter(sk: any, q: string): boolean
	if q == "" then
		return true
	end
	local lower = string.lower(q)
	return string.find(string.lower(sk.name or ""), lower, 1, true) ~= nil
		or string.find(string.lower(sk.description or ""), lower, 1, true) ~= nil
		or string.find(string.lower(sk.category or ""), lower, 1, true) ~= nil
end

local function installed_tab(state: State): any
	local cat_chips: { any } = {}
	for _, cat in state.categories do
		local enabled = cat.enabled ~= false
		table.insert(
			cat_chips,
			ui.button {
				`{cat.name} ({cat.count or cat.skill_count or 0})`,
				small = true,
				variant = if enabled then "primary" else "outline",
				msg = { toggle_category = cat.name, enabled = not enabled },
			}
		)
	end

	local cards: { any } = {}
	for _, sk in state.skills do
		if matches_filter(sk, state.filter) then
			local enabled = sk.enabled ~= false
			table.insert(
				cards,
				ui.row {
					key = string.sub(string.gsub(`sk_{sk.source or ""}_{sk.name or ""}`, "[^%w_%-]", "_"), 1, 64),
					class = "page-card",
					align = "center",
					ui.column {
						grow = true,
						gap = "none",
						ui.row {
							align = "center",
							gap = "small",
							ui.text { sk.display_name or sk.name, weight = "semibold" },
							sk.category and ui.row { class = "tag-pill", ui.text { sk.category, size = "small" } },
							sk.quarantined and ui.row { class = "tag-pill", state = "danger", ui.text { "Quarantined", size = "small" } },
							sk.eligible == false and ui.row { class = "tag-pill", state = "warning", ui.text { "Missing deps", size = "small" } },
						},
						sk.description and ui.text { sk.description, size = "small", tone = "muted", wrap = true },
					},
					ui.row {
						gap = "small",
						ui.button {
							"Inspect",
							icon = "eye",
							small = true,
							variant = "ghost",
							msg = { inspect_skill = { source = sk.source or "", skill = sk.name } },
						},
						ui.button {
							if enabled then "Disable" else "Enable",
							small = true,
							variant = if enabled then "outline" else "primary",
							msg = { toggle_skill = { source = sk.source or "", skill = sk.name, enabled = not enabled } },
						},
					},
				}
			)
		end
	end

	return ui.column {
		gap = "normal",
		#cat_chips > 0 and ui.column {
			gap = "small",
			ui.text { "Bundled Skill Categories", size = "small", weight = "medium", tone = "muted" },
			ui.row { gap = "small", wrap = true, table.unpack(cat_chips) },
		},
		ui.input {
			id = "sk-filter",
			value = state.filter,
			placeholder = "Filter skills by name, category, or description…",
			change = "filter",
		},
		state.selected_detail and ui.column {
			class = "page-form",
			ui.row {
				align = "center",
				ui.text { state.selected_detail.display_name or state.selected_detail.name or "Skill Detail", weight = "semibold" },
				ui.spacer(),
				ui.button { icon = "x", small = true, variant = "ghost", msg = "close-detail" },
			},
			state.selected_detail.body and markdown { text = state.selected_detail.body }
				or ui.text { state.selected_detail.description or "No SKILL.md body available.", size = "small", tone = "muted", wrap = true },
		},
		#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
			or ui.text { if state.loading then "Loading skills…" else "No skills match your filter.", size = "small", tone = "muted" },
	}
end

local function repos_tab(state: State): any
	local cards: { any } = {}
	for _, repo in state.repos do
		table.insert(
			cards,
			ui.row {
				key = string.sub(string.gsub("repo_" .. tostring(repo.source or ""), "[^%w_%-]", "_"), 1, 64),
				class = "page-card",
				align = "center",
				ui.icon { name = "git-branch", size = "normal" },
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { repo.repo_name or repo.source, weight = "semibold" },
						ui.row { class = "tag-pill", ui.text { `{repo.enabled_count or 0}/{repo.skill_count or 0} enabled`, size = "small" } },
						repo.quarantined and ui.row { class = "tag-pill", state = "danger", ui.text { "Quarantined", size = "small" } },
					},
					ui.text { repo.source or "", size = "small", tone = "muted" },
				},
				repo.quarantined and ui.button {
					"Unquarantine",
					small = true,
					variant = "outline",
					msg = { unquarantine_repo = repo.source },
				},
				ui.button {
					icon = "trash-2",
					small = true,
					variant = "ghost",
					tooltip = "Remove repository",
					msg = { remove_repo = repo.source },
				},
			}
		)
	end

	return ui.column {
		gap = "normal",
		ui.column {
			class = "page-form",
			ui.text { "Install Skill Repository", weight = "semibold" },
			ui.row {
				gap = "small",
				ui.input {
					id = "sk-repo-url",
					value = state.install_source,
					placeholder = "owner/repo or https://github.com/owner/repo",
					change = "install-source",
					submit = "install-repo",
					grow = true,
				},
				ui.button {
					if state.installing then "Installing…" else "Install",
					icon = "download",
					variant = "primary",
					disabled = state.installing or state.install_source == "",
					msg = "install-repo",
				},
			},
		},
		#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
			or ui.text { "No external skill repositories installed.", size = "small", tone = "muted" },
	}
end

local function clawhub_tab(state: State): any
	local cards: { any } = {}
	for _, hit in state.clawhub_results do
		local ref = hit.reference or hit.slug or hit.name or ""
		table.insert(
			cards,
			ui.row {
				key = string.sub(string.gsub("hub_" .. tostring(ref), "[^%w_%-]", "_"), 1, 64),
				class = "page-card",
				align = "center",
				ui.column {
					grow = true,
					gap = "none",
					ui.row {
						align = "center",
						gap = "small",
						ui.text { hit.name or hit.slug or ref, weight = "semibold" },
						hit.version and ui.row { class = "tag-pill", ui.text { "v" .. hit.version, size = "small" } },
					},
					hit.description and ui.text { hit.description, size = "small", tone = "muted", wrap = true },
				},
				ui.button {
					"Install",
					icon = "download",
					small = true,
					variant = "primary",
					disabled = state.installing,
					msg = { clawhub_install = ref },
				},
			}
		)
	end

	return ui.column {
		gap = "normal",
		ui.row {
			gap = "small",
			ui.input {
				id = "sk-clawhub-q",
				value = state.clawhub_query,
				placeholder = "Search clawhub.ai skills (e.g. git, docker, calendar)…",
				change = "clawhub-query",
				submit = "clawhub-search",
				grow = true,
			},
			ui.button {
				if state.clawhub_searching then "Searching…" else "Search ClawHub",
				icon = if state.clawhub_searching then "loader-circle" else "search",
				variant = "primary",
				disabled = state.clawhub_searching or state.clawhub_query == "",
				msg = "clawhub-search",
			},
		},
		#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
			or ui.text {
				if state.clawhub_searching then "Searching ClawHub…" else "Enter a query to search the ClawHub skills registry.",
				size = "small",
				tone = "muted",
			},
	}
end

local function initial_state(): State
	return {
		tab = "installed",
		loading = false,
		filter = "",
		skills = {},
		repos = {},
		categories = {},
		selected_detail = nil,
		install_source = "",
		installing = false,
		clawhub_query = "",
		clawhub_searching = false,
		clawhub_results = {},
		scanning = false,
		scan_summary = nil,
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "Skills",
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
				local tab = state.tab
				local skin_override = state.skin_override
				state = initial_state()
				state.tab = tab
				state.skin_override = skin_override
				state.generation = msg.value.generation
				if not msg.value.connected then return state end
			end
			if msg.value and msg.value.connected and #state.skills == 0 and not state.loading then
				state.loading = true
				return state, load_all()
			end
		elseif type(msg) == "table" and msg.tab then
			state.tab = msg.tab
			state.notice = nil
			state.error = nil
			if msg.sync then
				return state, { { to = "settings-window", msg = { sync_location = { page = "skills", tab = state.tab } } } }
			end
		elseif type(msg) == "table" and msg.msg == "filter" then
			state.filter = msg.value or ""
		elseif type(msg) == "table" and msg.toggle_skill then
			local t = msg.toggle_skill
			local method = if t.enabled then "skills.skill.enable" else "skills.skill.disable"
			return state, { rpc(method, { source = t.source, skill = t.skill }, "sk-mutated") }
		elseif type(msg) == "table" and msg.toggle_category then
			return state, { rpc("skills.bundled.toggle_category", { category = msg.toggle_category, enabled = msg.enabled }, "sk-mutated") }
		elseif type(msg) == "table" and msg.inspect_skill then
			return state, { rpc("skills.skill.detail", msg.inspect_skill, "sk-detail") }
		elseif msg == "close-detail" then
			state.selected_detail = nil
		elseif msg == "security-scan" then
			state.scanning = true
			state.scan_summary = nil
			return state, { rpc("skills.security.scan", {}, "sk-scan") }
		elseif msg == "emergency-disable" then
			return state, { rpc("skills.emergency_disable", {}, "sk-mutated") }
		elseif type(msg) == "table" and msg.msg == "install-source" then
			state.install_source = msg.value or ""
		elseif msg == "install-repo" or (type(msg) == "table" and msg.msg == "install-repo") then
			local src = string.gsub(state.install_source, "^%s*(.-)%s*$", "%1")
			if src ~= "" then
				state.installing = true
				state.error = nil
				return state, { rpc("skills.install", { source = src }, "sk-installed") }
			end
		elseif type(msg) == "table" and msg.unquarantine_repo then
			return state, { rpc("skills.repos.unquarantine", { source = msg.unquarantine_repo }, "sk-mutated") }
		elseif type(msg) == "table" and msg.remove_repo then
			return state, { rpc("skills.repos.remove", { source = msg.remove_repo }, "sk-mutated") }
		elseif type(msg) == "table" and msg.msg == "clawhub-query" then
			state.clawhub_query = msg.value or ""
		elseif msg == "clawhub-search" or (type(msg) == "table" and msg.msg == "clawhub-search") then
			local q = string.gsub(state.clawhub_query, "^%s*(.-)%s*$", "%1")
			if q ~= "" then
				state.clawhub_searching = true
				state.error = nil
				return state, { rpc("skills.clawhub.search", { query = q }, "sk-clawhub-search") }
			end
		elseif type(msg) == "table" and msg.clawhub_install then
			state.installing = true
			state.error = nil
			return state, { rpc("skills.clawhub.install", { reference = msg.clawhub_install }, "sk-installed") }
		elseif type(msg) == "table" and msg.reply == "sk-api" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.skills = msg.data.skills or msg.data
				local on = 0
				for _, sk in state.skills do
					if type(sk) == "table" and sk.enabled ~= false then
						on += 1
					end
				end
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "skills",
								active = on > 0,
								badge = if on > 0 then `{on} on` else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				return state, { rpc("skills.list", {}, "sk-list-fallback") }
			end
		elseif type(msg) == "table" and msg.reply == "sk-list-fallback" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.skills = msg.data.skills or msg.data
				local on = 0
				for _, sk in state.skills do
					if type(sk) == "table" and sk.enabled ~= false then
						on += 1
					end
				end
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "skills",
								active = on > 0,
								badge = if on > 0 then `{on} on` else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load skills"
			end
		elseif type(msg) == "table" and msg.reply == "sk-repos" then
			if msg.ok and type(msg.data) == "table" then
				state.repos = msg.data.repos or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "sk-cats" then
			if msg.ok and type(msg.data) == "table" then
				state.categories = msg.data.categories or msg.data
			end
		elseif type(msg) == "table" and msg.reply == "sk-detail" then
			if msg.ok then
				state.selected_detail = msg.data
			else
				state.error = msg.error or "Failed to load skill detail"
			end
		elseif type(msg) == "table" and msg.reply == "sk-scan" then
			state.scanning = false
			if msg.ok and type(msg.data) == "table" then
				state.scan_summary = if msg.data.results ~= nil then report_text(msg.data.results, "") else msg.data.message or "The scanner returned no report."
			else
				state.error = msg.error or "Security scan failed"
			end
		elseif type(msg) == "table" and msg.reply == "sk-installed" then
			state.installing = false
			if msg.ok then
				state.install_source = ""
				state.notice = "Skill installed"
				return state, load_all()
			else
				state.error = msg.error or "Installation failed"
			end
		elseif type(msg) == "table" and msg.reply == "sk-clawhub-search" then
			state.clawhub_searching = false
			if msg.ok and type(msg.data) == "table" then
				state.clawhub_results = msg.data.results or msg.data.skills or msg.data
			else
				state.error = msg.error or "ClawHub search failed"
			end
		elseif type(msg) == "table" and msg.reply == "sk-mutated" then
			if msg.ok then
				state.notice = "Skills updated"
				return state, load_all()
			else
				state.error = msg.error or "Skill action failed"
			end
		end
	end,

	view = function(state: State, app: any)
		local skin = if state.skin_override == "macos" or state.skin_override == "windows" or state.skin_override == "linux"
			then state.skin_override
			elseif app.window and app.window.platform == "windows" then "windows"
			elseif app.window and app.window.platform == "linux" then "linux"
			else "macos"
		local connected = app.moltis and app.moltis.connected == true
		if not connected then
			return ui.column {
				class = "page-shell",
				grow = true,
				scroll = true,
				settings_hero {
					title = "Skills",
					description = "Enable bundled skills, install Git skill packs, or search ClawHub.",
					icon = "sparkles",
					color = "#d97706",
					gradient = "180deg, #f59e0b, #c2610c",
					skin = skin,
				},
				settings_empty {
					icon = "sparkles",
					skin = skin,
					title = "Connect to manage skills",
					description = "Connect to a Moltis daemon to browse bundled skills and repositories.",
				},
			}
		end

		local body = if state.tab == "repos"
			then repos_tab(state)
			elseif state.tab == "clawhub" then clawhub_tab(state)
			else installed_tab(state)

		return ui.column {
			class = "page-shell",
			grow = true,
			scroll = true,
			settings_hero {
				title = "Skills",
				description = "Enable bundled skills, install Git skill packs, or search ClawHub.",
				icon = "sparkles",
				color = "#d97706",
				gradient = "180deg, #f59e0b, #c2610c",
				skin = skin,
				ui.button {
					if state.scanning then "Scanning…" else "Security Scan",
					icon = "shield-check",
					small = true,
					variant = "outline",
					disabled = state.scanning,
					msg = "security-scan",
				},
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			ui.row {
				align = "center",
				settings_tabs {
					selected = state.tab,
					skin = skin,
					options = {
						{ id = "installed", label = `Skills ({#state.skills})`, msg = { tab = "installed", sync = true } },
						{ id = "repos", label = `Repositories ({#state.repos})`, msg = { tab = "repos", sync = true } },
						{ id = "clawhub", label = "ClawHub Registry", msg = { tab = "clawhub", sync = true } },
					},
				},
			},
			state.scan_summary and ui.row { class = "page-card", ui.text { state.scan_summary, size = "small", wrap = true } },
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			body,
		}
	end,
}
