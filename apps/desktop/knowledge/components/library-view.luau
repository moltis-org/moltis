-- The host owns the three-column Library. Moonbase still owns navigation,
-- paging, the block editor, conflict handling and both other layouts.
local note_page = use "note-page"
local ask = use "ask-note"

local function list(s: any)
	local view = s.views.list or {}
	local rows = view.rows or {}
	local offset = view.offset or 0
	local folders = {}
	for _, pair in { { "all", "All notes" }, { "notes", "Notes" }, { "journal", "Journal" }, { "wiki", "Wiki" } } do
		table.insert(folders, ui.button { pair[2], small = true, variant = if s.section == pair[1] then "outline" else "ghost", msg = { section = pair[1] } })
	end
	return ui.column { grow = true, class = "mb-card", padding = "small",
		ui.input { id = "knowledge-search", placeholder = "Search notes", value = s.query, change = { query = true }, keys = { escape = { query = true, clear = true } } },
		ui.row { wrap = true, gap = "none", table.unpack(folders) },
		ui.row { align = "center", if s.tag then ui.button { `# {s.tag}`, icon = "x", small = true, variant = "outline", msg = { tag = s.tag } } else ui.text { `{view.total or #rows} notes`, class = "mb-muted mb-small" }, ui.spacer(),
			ui.button { icon = "square-pen", tooltip = "New note", variant = "ghost", small = true, msg = "new" } },
		ui.list { id = "knowledge-list", count = view.total or (offset + #rows + (if #rows >= 200 then 1 else 0)),
			row_height = 82, grow = true, range = { page = true }, row = function(i)
				local row = rows[i - offset]
				if not row then return ui.text { "…" } end
				return ui.column { class = "mb-note-row", height = 76, selected = row.path == s.open, msg = { open = row.path },
					ui.text { row.title, truncate = true, class = "mb-note-row-title" },
					ui.text { row.excerpt or row.snippet or "", truncate = true, class = "mb-note-row-excerpt" },
					ui.text { row.path, truncate = true, class = "mb-muted mb-small" } }
			end },
	}
end

local function inspector(s: any, note: any)
	local ctx = s.views.context or {}
	local tabs, body = {}, {}
	for _, pair in { { "links", "Links" }, { "outline", "Outline" }, { "ask", "Ask Moltis" } } do
		table.insert(tabs, ui.button { pair[2], small = true, variant = if s.tab == pair[1] then "primary" else "ghost", msg = { tab = pair[1] } })
	end
	if s.tab == "outline" then
		for _, heading in (ctx.info or {}).headings or {} do
			table.insert(body, ui.text { heading[2], wrap = true })
		end
		if #body == 0 then table.insert(body, ui.text { "No headings yet.", class = "mb-muted" }) end
	elseif s.tab == "ask" and note and note.text then
		table.insert(body, ask { id = note.hash or "ask-note", path = s.open, text = note.text })
	else
		for _, group in { { "Backlinks", ctx.backlinks or {} }, { "Unlinked mentions", ctx.mentions or {} } } do
			table.insert(body, ui.text { `{group[1]} · {#group[2]}`, class = "mb-section-label" })
			for _, ref in group[2] do
				table.insert(body, ui.column { class = "mb-ref", msg = { open = ref.path },
					ui.text { ref.title, class = "mb-ref-title" }, ui.text { ref.context or ref.snippet or "", lines = 3, class = "mb-ref-context" } })
			end
		end
	end
	return ui.column { grow = true, class = "mb-card", padding = "small",
		ui.row { gap = "none", wrap = true, table.unpack(tabs) },
		ui.column { grow = true, scroll = true, table.unpack(body) } }
end

return component {
	title = "Knowledge Library", category = "Moonbase", icon = "book-open",
	description = "Search and edit personal Markdown with links and a contextual assistant.",
	props = { state = "Moonbase library state", notes = "Vault summary" },
	build = function(props: any)
		local s = props.state
		local note = s.views.note
		local tags = {}
		local properties = note and note.info and note.info.props
		if properties and type(properties.tags) == "table" then
			for _, tag in properties.tags do
				if type(tag) == "string" and #tags < 3 then
					table.insert(tags, ui.button { `# {tag}`, small = true, variant = if s.tag == tag then "primary" else "outline", msg = { tag = tag } })
				end
			end
			-- The page renders the remaining front matter below its title.
			note = table.clone(note)
			note.info = table.clone(note.info)
			note.info.props = table.clone(properties)
			if #properties.tags == #tags then note.info.props.tags = nil end
		end
		local source = note and note.text and string.match(note.text, "\nmoltis_source_id: ([a-f0-9]+)\n")
		return ui.hsplit { id = "knowledge-library", divider = false,
			ui.pane { size = 260, min = 190, fixed = true, class = "mb-pane", list(s) },
			ui.pane { class = "mb-pane", ui.column { class = "mb-card", grow = true,
				ui.row { class = "mb-card-head", align = "center",
					ui.row { grow = true, gap = "small", table.unpack(tags) },
					source and ui.button { "Open conversation", small = true, variant = "ghost", to = "provider:moltis", msg = { knowledge_source = source } },
					s.open and ui.button { icon = "trash-2", small = true, variant = "ghost", tooltip = "Move to trash", msg = "trash" } },
				s.notice and ui.text { s.notice.text, wrap = true, tone = s.notice.tone, msg = if s.notice.open then { open = s.notice.open } else nil },
				if note and note.text then ui.column { grow = true, scroll = true, note_page { id = "mb-library", note = note } }
				else ui.text { if s.open then "Opening…" else "Select or create a note.", class = "mb-muted" } } },
			ui.pane { size = 300, min = 240, fixed = true, class = "mb-pane-last", inspector(s, note) } }
	end,
}
