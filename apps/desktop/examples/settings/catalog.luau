-- The same ordering drives the sidebar, search, keyboard navigation and review.
local pages, screens, byName = {}, {}, {}
local function page(group, name, icon, tabs)
	local entry = { group = group, name = name, icon = icon, tabs = {} }
	table.insert(pages, entry)
	byName[name] = entry
	for _, tab in tabs do
		local screen = { id = #screens + 1, parent = entry, name = tab, title = name .. " / " .. tab }
		table.insert(screens, screen)
		table.insert(entry.tabs, screen)
	end
end

page("Preferences", "General", "user", {"Appearance", "Profile", "Imports"})
page("Preferences", "Voice", "mic", {"Speech to text", "Text to speech", "Voice personas", "Input settings"})
page("Preferences", "Environment", "code", {"Variables", "API keys"})
page("Network", "Servers", "server", {"Connections", "Nearby", "Cloud"})
page("Network", "Nodes", "network", {"Computers", "Pairing"})
page("Network", "Relay & tunnels", "link", {"Sheprd Relay", "Tailscale", "NetBird", "ngrok", "Cloudflare"})
page("Workspace", "AI Providers", "layers", {"Providers", "Model catalog", "Local models"})
page("Workspace", "Agents", "cpu", {"Personas", "Workspace files", "Presets & modes", "External ACP"})
page("Workspace", "Projects", "folder", {"Projects"})
page("Workspace", "Memory", "layout-grid", {"Memory search"})
page("Workspace", "Skills", "sparkles", {"Installed", "Repositories", "ClawHub"})
page("Workspace", "MCP Servers", "link", {"Servers", "Defaults"})
page("Integrations", "Channels", "message-square", {"Accounts", "Add channel", "Senders"})
page("Integrations", "Connectors", "link", {"Accounts", "Datasets", "Sync runs"})
page("Integrations", "Automation", "clock", {"Cron jobs", "Heartbeat", "Hooks", "Webhooks", "History"})
page("System", "Sandboxes", "box", {"Containers", "Images"})
page("System", "Gateway", "server", {"Service"})
page("System", "moltis.toml", "file-code", {"moltis.toml"})
page("System", "Monitoring", "activity", {"Overview", "Usage", "Network audit"})
page("System", "Logs", "terminal", {"Console"})

local keywords = {
	Appearance = "theme light dark window", Profile = "name emoji identity", Imports = "claude codex hermes openclaw",
	["Speech to text"] = "whisper stt transcription", ["Text to speech"] = "tts playback", Variables = "secret env",
	["API keys"] = "permissions security scopes", Connections = "ssh https gateway", Cloud = "digitalocean",
	Computers = "mesh paired", ["Sheprd Relay"] = "remote access devices phone", Providers = "openai anthropic ollama",
	["Local models"] = "huggingface gguf", ["Workspace files"] = "soul.md agents.md", ["Memory search"] = "qmd memory.md",
	Accounts = "telegram discord slack", Service = "graphql daemon", ["moltis.toml"] = "config editor",
	["Network audit"] = "traffic proxy", Console = "tail traces debug errors",
}

local function matches(text, query)
	return string.find(string.lower(text), string.lower(query), 1, true) ~= nil
end

local function search(query)
	local result = {}
	for _, screen in screens do
		if matches(screen.title .. " " .. (keywords[screen.name] or ""), query) then
			table.insert(result, screen)
		end
	end
	return result
end

local function records(list, description)
	local rows = {}
	for _, name in list do
		table.insert(rows, { name, description })
	end
	return rows
end

-- Only illustrative data. Never ask the user to paste a credential.
local function fixtures()
	return {
		Variables = {{"EDITOR","zed"},{"LANG","en_US.UTF-8"},{"SEARCH_API_KEY","••••••••"},{"WORKSPACE","~/Developer"}},
		["API keys"] = {{"Studio Mac","Operator · Last used 4 min ago"},{"Travel laptop","Read only · Last used yesterday"}},
		["Voice personas"] = {{"Avery","Warm · Conversational"},{"Riley","Neutral · Measured"}},
		Connections = {{"Local gateway","This Mac · 127.0.0.1:13131"},{"Studio","SSH · studio.example"}},
		Computers = {{"Build Mac","macOS · Apple M2 Pro","Builds & tools"},{"Studio PC","Linux · x86_64","Local models"}},
		Pairing = {{"Lab Mini","macOS · Local network","Workspace tools"}},
		["Sheprd Relay"] = {{"Personal iPhone","Last seen 3 minutes ago"}},
		Providers = {{"OpenAI","OAuth"},{"Anthropic","API key"},{"Ollama","localhost:11434"}},
		["Model catalog"] = {{"GPT-5","OpenAI"},{"GPT-5 mini","OpenAI"},{"Claude Sonnet","Anthropic"},{"Claude Haiku","Anthropic"},{"Qwen3","Ollama"},{"Gemma 3","Ollama"}},
		["Local models"] = {{"Qwen3","8B · Q4_K_M · 5.2 GB"},{"Gemma 3","4B · Q4_K_M · 3.3 GB"}},
		Personas = {{"Moltis","Default assistant · GPT-5"},{"Researcher","Sources and synthesis · Claude Sonnet"}},
		Projects = {{"Moltis","~/Developer/moltis"},{"Field notes","~/Documents/field-notes"},{"Website","~/Developer/website"},{"Sandbox","~/Developer/sandbox"}},
		["Memory search"] = {{"MEMORY.md","Use local time for reminders."},{"memory/monday.md","Weekly planning happens on Monday."},{"memory/build.md","The staging build uses a separate gateway."}},
		Installed = records({"Code review","Web search","Calendar","GitHub","Weather","Notes","PDF reader","Shell","Transcription","Image analysis","Mail","Reminders"}, "Workspace skill"),
		Repositories = {{"workspace/essentials","8 skills · Updated yesterday"},{"community/office","4 skills · Updated yesterday"}},
		Servers = {{"Filesystem","stdio · 11 tools"},{"GitHub","Streamable HTTP · 7 tools"}},
		Channels = {{"Telegram","Personal · @sample_bot"},{"Discord","Community · #assistant"}},
		Senders = {{"Sam","Telegram · Pairing request"}},
		Approved = records({"Alex","Morgan"}, "Telegram · Direct messages"),
		Connectors = {{"GitHub","Engineering · 4 datasets"},{"Calendar","Personal · 2 datasets"},{"Drive","Work · 2 datasets"}},
		Datasets = records({"Issues","Pull requests","Commits","Releases","Events","Calendars","Documents","Folders"}, "Synchronized dataset"),
		["Cron jobs"] = {{"Morning briefing","Daily at 08:00"},{"Inbox summary","Every 2 hours"},{"Team digest","Fridays at 16:00"},{"Refresh index","Daily at 23:00"},{"Weekly review","Sundays at 18:00"}},
		Hooks = {{"Before tool call","Check workspace permissions"},{"Session ended","Save a conversation summary"}},
		Webhooks = {{"GitHub events","Bearer token · 12 deliveries"}},
		Containers = {{"Research","ubuntu:24.04 · 512 MB"},{"Development","moltis:latest · 256 MB"}},
		Images = {{"ubuntu:24.04","1.2 GB","In use"},{"alpine:3.21","9 MB","Unused"},{"debian:bookworm","122 MB","Unused"},{"moltis:latest","830 MB","In use"}},
		["Network audit"] = {{"api.openai.com","Allowed"},{"tracker.example","Denied"},{"api.anthropic.com","Allowed"},{"github.com","Allowed"},{"telemetry.example","Denied"}},
	}
end

local fields = {
	Profile = {"Assistant name","Your name","Emoji"},
	Variables = {"Variable name","Value"}, ["API keys"] = {"Label","Scope"},
	Connections = {"Display name","Gateway URL or SSH alias","Remote port"}, Providers = {"Provider name","Authentication","Base URL","Default model"},
	Personas = {"Name","Description","Model","SOUL.md"}, Projects = {"Project name","Directory","Branch prefix","Setup command","Teardown command","Sandbox image","Project context"},
	Servers = {"Server name","Transport","Command or endpoint","Arguments","Environment"},
	Channels = {"Channel","Account ID","DM policy","Model override","Advanced JSON"},
	Connectors = {"Connector","Account label"}, ["Cron jobs"] = {"Job name","Schedule","Time zone","Action","Prompt","Model"},
	Hooks = {"Event","Command","Timeout"}, Webhooks = {"Name","Authentication","Instructions"},
	Repositories = {"Repository","Description"}, ["Voice personas"] = {"Name","Voice style","Accent"},
}

local function destination(screen)
	return if screen.name == "Accounts" then screen.parent.name else screen.name
end

local samples = {
	{"INFO", "gateway", "Listening on 127.0.0.1:13131"},
	{"DEBUG", "memory", "Index ready · 184 chunks"},
	{"INFO", "mcp", "Connected to filesystem · 11 tools"},
	{"INFO", "gateway::ws", "Desktop connected · session resumed"},
	{"DEBUG", "scheduler", "Next heartbeat in 30 min"},
	{"WARN", "ollama", "Model list timed out · retrying in 2s"},
	{"DEBUG", "gateway::rpc", "models.list completed in 38 ms"},
	{"INFO", "ollama", "Connected to localhost:11434 · 2 models"},
	{"ERROR", "connectors", "Calendar sync failed · authorization expired"},
	{"TRACE", "gateway::rpc", "providers.list request received"},
	{"INFO", "providers", "Checking provider health"},
	{"DEBUG", "providers", "OpenAI responded in 182 ms"},
	{"INFO", "providers", "Anthropic responded in 247 ms"},
	{"WARN", "ollama", "Cold start · waiting for model to load"},
	{"INFO", "ollama", "Model ready in 2.4s"},
	{"INFO", "providers", "All 3 providers reachable"},
}
