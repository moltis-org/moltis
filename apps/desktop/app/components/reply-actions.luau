-- Local state belongs to one finalized answer. Provider replies return to this
-- component instance, even after another answer has arrived.
local menu = use "menu"
local retries = {
	{ "Try again", "refresh-cw", "Please try again with a different response." },
	{ "Add details", "list-plus", "Please provide more details and expand on your answer." },
	{ "More concise", "list-minus", "Please be more concise and brief in your response." },
}

return component {
	title = "Reply actions",
	category = "Agents",
	icon = "refresh-cw",
	description = "Follow up, listen to, fork or rate a completed answer.",
	when = "Below an assistant reply with a gateway target.",
	props = { target = "Message identifiers", session = "Chat key", generation = "Server generation",
		epoch = "Connection epoch", voice = "Speech available", player_error = "Local player installation help", feedback = "Ratings available", working = "Turn running" },
	example = { target = { index = 1 }, session = "main" },
	init = function(previous: any)
		return previous or {}
	end,
	update = function(state: any, msg: any, props: any)
		local t = props.target
		local function request(fields: any)
			fields.expected_generation = props.generation
			fields.reply_epoch = props.epoch
			fields.chat = props.session
			state.error = nil
			return state, { { to = "provider:moltis", msg = fields } }
		end
		if msg == "retry" then
			state.open = not state.open
		elseif msg == "dismiss" then
			state.open = false
		elseif type(msg) == "table" and msg.retry then
			state.open = false
			if not props.working and not state.sending then
				state.sending = true
				return request { prompt = retries[msg.retry][3], id = "retry" }
			end
		elseif msg == "player-help" then
			state.error = if state.error == props.player_error then nil else props.player_error
		elseif msg == "voice" and not props.player_error then
			local stop = state.playing
			state.playing = true
			return request { voice = if stop then "stop" else "play", target = t, id = "voice" }
		elseif msg == "positive" or msg == "negative" then
			if state.pending then return state end
			state.pending = if state.rating == msg then "clear" else msg
			return request { rpc = "feedback.submit", id = "rate",
				params = { sessionKey = props.session, messageId = t.run_id, signal = state.pending } }
		elseif type(msg) == "table" and msg.reply then
			state.error = if msg.ok then nil else msg.error or "Reply action failed"
			if msg.reply == "rate" then
				local result = msg.data or {}
				if msg.ok and result.ok then
					state.rating = if state.pending == "clear" then nil else state.pending
				elseif msg.ok then
					state.error = if result.outcome == "unknown_message" then "This message is too old to rate"
						elseif result.outcome == "disabled" then "Feedback collection is turned off"
						else "Could not record feedback"
				end
				state.pending = nil
			elseif msg.reply == "voice" then
				state.playing = false
				if msg.ok and msg.audio then state.generated = true end
			elseif msg.reply == "retry" then
				state.sending = false
			end
		end
		return state
	end,
	build = function(props: any, state: any)
		local t = props.target
		local retry = ui.button { icon = "refresh-cw", tooltip = "Retry", small = true, variant = "ghost",
			disabled = props.working or state.sending == true, msg = "retry" }
		if state.open then
			local items = {}
			for i, option in retries do
				table.insert(items, { id = tostring(i), label = option[1], icon = option[2], msg = { retry = i } })
			end
			retry = ui.popover { open = true, dismiss = "dismiss", side = "bottom", align = "start", width = 190,
				content = menu { items = items }, retry }
		end
		local function thumb(signal: string, icon: string, title: string)
			local active = state.rating == signal
			return ui.button { icon = icon, tooltip = if active then "Remove rating" else title, small = true,
				variant = if active then "primary" else "ghost", disabled = state.pending ~= nil, msg = signal }
		end
		local rate = props.feedback and t.run_id
		local audio = t.audio or state.generated
		return ui.row { gap = "none", align = "center", wrap = true,
			retry,
			(audio or (props.voice and (t.run_id or t.index))) and (if props.player_error then
				ui.button { icon = "info", tooltip = props.player_error, small = true, variant = "ghost", msg = "player-help" }
			else ui.button {
				icon = if state.playing then "square" elseif audio then "play" else "mic",
				tooltip = if state.playing then "Stop voice" elseif audio then "Play voice" else "Voice it",
				small = true, variant = "ghost", msg = "voice",
			}),
			t.index and ui.button { icon = "git-fork", tooltip = "Fork into new session", small = true, variant = "ghost",
				to = "chat", msg = { fork_session = props.session, fork_point = t.index + 1, generation = props.generation, epoch = props.epoch } },
			rate and thumb("positive", "thumbs-up", "Good response"),
			rate and thumb("negative", "thumbs-down", "Bad response"),
			state.error and ui.text { state.error, size = "small", tone = "danger", wrap = true },
		}
	end,
}
