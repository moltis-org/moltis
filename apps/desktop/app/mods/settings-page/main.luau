-- This instance follows Settings between its own native window and the
-- main window's context. The mounted page keeps its usual message address.
return mod {
	title = "Settings page",
	subscribe = { "app/window" },

	init = function()
		return {}
	end,

	update = function(state, msg, props)
		if props and props.window_revision and type(msg) == "table" and msg.topic == "app/window" then
			return state, { { to = "parent", msg = { page_window = props.window_revision } } }
		end
	end,

	view = function(_, _, props)
		return ui.mount(if props and props.page then props.page else "settings")
	end,
}
