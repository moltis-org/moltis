-- MCP Servers workspace: inspect configured Model Context Protocol servers,
-- view live discovered tools per server, enable/disable/restart/remove, add
-- stdio/SSE/HTTP servers, and configure global MCP timeout.

local settings_hero = use "settings-hero"
local settings_group = use "settings-group"
local settings_item = use "settings-item"
local settings_empty = use "settings-empty"

type State = {
	skin_override: string?,
	generation: number?,
	loading: boolean,
	servers: { any },
	expanded_server: string?,
	expanded_tools: { any },
	tools_loading: boolean,
	-- Add server form
	show_form: boolean,
	form_transport: string,
	form_name: string,
	form_command: string,
	form_args: string,
	form_url: string,
	form_env: string,
	saving: boolean,
	-- Global config
	timeout_secs: string,
	notice: string?,
	error: string?,
}

local function rpc(method: string, params: any, id: string): any
	return { to = "provider:moltis", msg = { rpc = method, params = params, id = id } }
end

local function load_all(): { any }
	return {
		rpc("mcp.list", {}, "mcp-list"),
		rpc("mcp.config.get", {}, "mcp-cfg"),
	}
end

local function parse_args(text: string): { string }
	local out: { string } = {}
	for tok in string.gmatch(text, "%S+") do
		table.insert(out, tok)
	end
	return out
end

local function parse_env(text: string): { [string]: string }
	local env: { [string]: string } = {}
	for line in string.gmatch(text, "[^\r\n]+") do
		local k, v = string.match(line, "^%s*([%w_%-]+)%s*=%s*(.-)%s*$")
		if k and v then
			env[k] = v
		end
	end
	return env
end

local function initial_state(): State
	return {
		loading = false,
		servers = {},
		expanded_server = nil,
		expanded_tools = {},
		tools_loading = false,
		show_form = false,
		form_transport = "stdio",
		form_name = "",
		form_command = "",
		form_args = "",
		form_url = "",
		form_env = "",
		saving = false,
		timeout_secs = "30",
		notice = nil,
		error = nil,
	}
end

return mod {
	title = "MCP Servers",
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
			if msg.value and msg.value.connected and #state.servers == 0 and not state.loading then
				state.loading = true
				return state, load_all()
			end
		elseif msg == "toggle-form" then
			state.show_form = not state.show_form
			state.error = nil
		elseif type(msg) == "table" and msg.transport then
			state.form_transport = msg.transport
		elseif type(msg) == "table" and msg.msg == "form-name" then
			state.form_name = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-cmd" then
			state.form_command = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-args" then
			state.form_args = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-url" then
			state.form_url = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "form-env" then
			state.form_env = msg.value or ""
		elseif type(msg) == "table" and msg.msg == "timeout-secs" then
			state.timeout_secs = msg.value or ""
		elseif msg == "save-timeout" then
			local n = tonumber(state.timeout_secs)
			if n and n > 0 then
				return state, { rpc("mcp.config.update", { request_timeout_secs = math.floor(n) }, "mcp-cfg-save") }
			end
		elseif msg == "add-server" then
			local name = string.gsub(state.form_name, "^%s*(.-)%s*$", "%1")
			if name == "" then
				state.error = "Server name is required"
				return state
			end
			local req: any = { name = name, transport = state.form_transport }
			if state.form_transport == "stdio" then
				req.command = string.gsub(state.form_command, "^%s*(.-)%s*$", "%1")
				local args = parse_args(state.form_args)
				req.args = if #args > 0 then args else nil
				req.env = parse_env(state.form_env)
			else
				req.url = string.gsub(state.form_url, "^%s*(.-)%s*$", "%1")
			end
			state.saving = true
			state.error = nil
			return state, { rpc("mcp.add", req, "mcp-added") }
		elseif type(msg) == "table" and msg.inspect_tools then
			if state.expanded_server == msg.inspect_tools then
				state.expanded_server = nil
				state.expanded_tools = {}
			else
				state.expanded_server = msg.inspect_tools
				state.expanded_tools = {}
				state.tools_loading = true
				return state, { rpc("mcp.tools", { name = msg.inspect_tools }, "mcp-tools") }
			end
		elseif type(msg) == "table" and msg.toggle_server then
			local method = if msg.enabled then "mcp.enable" else "mcp.disable"
			return state, { rpc(method, { name = msg.toggle_server }, "mcp-mutated") }
		elseif type(msg) == "table" and msg.restart_server then
			return state, { rpc("mcp.restart", { name = msg.restart_server }, "mcp-mutated") }
		elseif type(msg) == "table" and msg.remove_server then
			return state, { rpc("mcp.remove", { name = msg.remove_server }, "mcp-mutated") }
		elseif type(msg) == "table" and msg.reply == "mcp-list" then
			state.loading = false
			if msg.ok and type(msg.data) == "table" then
				state.servers = msg.data.servers or msg.data
				local on = 0
				for _, srv in state.servers do
					if type(srv) == "table" and srv.enabled ~= false then
						on += 1
					end
				end
				return state, {
					{
						to = "settings-window",
						msg = {
							page_status = {
								page = "mcp",
								active = on > 0,
								badge = if on > 0 then `{on} on` else nil,
								tone = "muted",
								generation = state.generation,
							},
						},
					},
				}
			elseif not msg.ok then
				state.error = msg.error or "Failed to load MCP servers"
			end
		elseif type(msg) == "table" and msg.reply == "mcp-cfg" then
			if msg.ok and type(msg.data) == "table" and msg.data.request_timeout_secs then
				state.timeout_secs = tostring(msg.data.request_timeout_secs)
			end
		elseif type(msg) == "table" and msg.reply == "mcp-cfg-save" then
			if msg.ok then
				state.notice = "Updated MCP request timeout"
			else
				state.error = msg.error or "Failed to update MCP config"
			end
		elseif type(msg) == "table" and msg.reply == "mcp-added" then
			state.saving = false
			if msg.ok then
				state.show_form = false
				state.form_name = ""
				state.form_command = ""
				state.form_args = ""
				state.form_url = ""
				state.form_env = ""
				state.notice = "Added MCP server"
				return state, load_all()
			else
				state.error = msg.error or "Failed to add MCP server"
			end
		elseif type(msg) == "table" and msg.reply == "mcp-tools" then
			state.tools_loading = false
			if msg.ok and type(msg.data) == "table" then
				state.expanded_tools = msg.data.tools or msg.data
			else
				state.error = msg.error or "Failed to load server tools"
			end
		elseif type(msg) == "table" and msg.reply == "mcp-mutated" then
			if msg.ok then
				state.notice = "MCP server updated"
				return state, load_all()
			else
				state.error = msg.error or "MCP action failed"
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
				ui.text { "Connect to a Moltis daemon to manage MCP servers.", tone = "muted" },
			}
		end

		local cards: { any } = {}
		for _, srv in state.servers do
			local running = srv.state == "running"
			local enabled = srv.enabled ~= false
			local expanded = state.expanded_server == srv.name
			local state_tone = if running then "success" elseif srv.state == "error" then "danger" else "warning"

			local tool_rows: { any } = {}
			if expanded then
				for _, t in state.expanded_tools do
					table.insert(
						tool_rows,
						ui.column {
							key = t.name or "",
							class = "code-box",
							gap = "none",
							ui.text { t.name or "", size = "small", weight = "semibold" },
							t.description and ui.text { t.description, size = "small", tone = "muted", wrap = true },
						}
					)
				end
			end

			table.insert(
				cards,
				ui.column {
					key = srv.name,
					class = "page-card",
					gap = "small",
					ui.row {
						align = "center",
						gap = "small",
						ui.icon { name = "plug", size = "normal" },
						ui.column {
							grow = true,
							gap = "none",
							ui.row {
								align = "center",
								gap = "small",
								ui.text { srv.display_name or srv.name, weight = "semibold" },
								ui.row { class = "tag-pill", state = state_tone, ui.text { srv.state or "stopped", size = "small" } },
								ui.row { class = "tag-pill", ui.text { srv.transport or "stdio", size = "small" } },
								srv.tool_count and ui.row { class = "tag-pill", ui.text { `{srv.tool_count} tools`, size = "small" } },
							},
							ui.text {
								if srv.url then srv.url else `{srv.command or ""} {table.concat(srv.args or {}, " ")}`,
								size = "small",
								tone = "muted",
								truncate = true,
							},
						},
						ui.button {
							if expanded then "Hide Tools" else "Tools",
							icon = "wrench",
							small = true,
							variant = "outline",
							msg = { inspect_tools = srv.name },
						},
						ui.button {
							"Restart",
							icon = "rotate-cw",
							small = true,
							variant = "outline",
							msg = { restart_server = srv.name },
						},
						ui.button {
							if enabled then "Disable" else "Enable",
							small = true,
							variant = if enabled then "ghost" else "primary",
							msg = { toggle_server = srv.name, enabled = not enabled },
						},
						ui.button {
							icon = "trash-2",
							small = true,
							variant = "ghost",
							tooltip = "Remove MCP server",
							msg = { remove_server = srv.name },
						},
					},
					expanded and state.tools_loading and ui.text { "Loading tools…", size = "small", tone = "muted" },
					expanded and not state.tools_loading and #tool_rows > 0 and ui.column { gap = "small", table.unpack(tool_rows) },
					expanded and not state.tools_loading and #tool_rows == 0 and ui.text { "No tools reported by this server.", size = "small", tone = "muted" },
				}
			)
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
				title = "MCP Servers",
				description = "Connect Model Context Protocol tool servers (stdio, SSE, Streamable HTTP).",
				icon = "plug",
				color = "#0d9488",
				gradient = "180deg, #14b8a6, #0f766e",
				skin = skin,
				ui.button { if state.show_form then "Close Form" else "Add Server", icon = "plus", small = true, variant = "primary", msg = "toggle-form" },
				ui.button { icon = "rotate-cw", small = true, variant = "outline", tooltip = "Refresh", msg = "load" },
			},
			state.notice and ui.row { class = "notice-ok", ui.text { state.notice, size = "small" } },
			state.error and ui.row { class = "error-box", ui.text { state.error, size = "small", wrap = true } },
			state.show_form and settings_group {
				title = "Add MCP Server",
				padded = true,
				skin = skin,
				ui.row {
					gap = "small",
					ui.button { "stdio", small = true, variant = if state.form_transport == "stdio" then "primary" else "outline", msg = { transport = "stdio" } },
					ui.button { "streamable-http", small = true, variant = if state.form_transport == "streamable-http" then "primary" else "outline", msg = { transport = "streamable-http" } },
					ui.button { "sse", small = true, variant = if state.form_transport == "sse" then "primary" else "outline", msg = { transport = "sse" } },
				},
				ui.input { id = "mcp-name", value = state.form_name, placeholder = "Server name (e.g. filesystem)", change = "form-name" },
				state.form_transport == "stdio" and ui.column {
					gap = "small",
					ui.row {
						gap = "small",
						ui.input { id = "mcp-cmd", value = state.form_command, placeholder = "Command (e.g. npx)", change = "form-cmd", width = 200 },
						ui.input { id = "mcp-args", value = state.form_args, placeholder = "Args (e.g. -y @modelcontextprotocol/server-filesystem /tmp)", change = "form-args", grow = true },
					},
					ui.input {
						id = "mcp-env",
						value = state.form_env,
						placeholder = "Environment variables (KEY=VALUE, one per line)",
						multiline = true,
						rows = 2,
						change = "form-env",
					},
				} or ui.input { id = "mcp-url", value = state.form_url, placeholder = "https://mcp.example.com/sse", change = "form-url" },
				ui.row {
					gap = "small",
					ui.button { if state.saving then "Adding…" else "Add MCP Server", icon = "plus", small = true, variant = "primary", disabled = state.saving, msg = "add-server" },
					ui.button { "Cancel", small = true, variant = "outline", msg = "toggle-form" },
				},
			},
			#cards > 0 and ui.column { gap = "small", table.unpack(cards) }
				or settings_empty {
					icon = "plug",
					skin = skin,
					title = if state.loading then "Loading MCP servers…" else "No MCP servers configured yet",
					description = "Add a stdio, SSE, or Streamable HTTP server to expose external tools to your agents.",
				},
			settings_group {
				title = "Global MCP Settings",
				skin = skin,
				settings_item {
					title = "Tool Call Timeout",
					description = "Maximum seconds to wait for an MCP server tool invocation.",
					ui.input { id = "mcp-timeout", value = state.timeout_secs, change = "timeout-secs", width = 90 },
					ui.button { "Save", small = true, variant = "outline", msg = "save-timeout" },
				},
			},
		}
	end,
}
