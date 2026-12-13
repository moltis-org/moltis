### Your morning brief

All checks passed on **Linux** and **macOS**. Telegram and Discord are connected. Two new senders are waiting for approval.

:::progress Delivery status
percent: 67
step: 2 of 3 deliveries complete
:::

```sheprd-luau
local ui = require("@sheprd/ui")
return sheprd.mod {
    init = function() return { channel = "Telegram" } end,
    update = function(state, msg)
        if msg == "choose" then
            return state, { sheprd.send("Review " .. state.channel .. " requests", {channel = state.channel}) }
        end
        state.channel = msg.value
        return state
    end,
    view = function(state)
        return ui.card {
            title = "Pending senders",
            ui.tabs {id = "channel", options = {"Telegram", "Discord"}, value = state.channel},
            ui.row {
                ui.text("One " .. state.channel .. " sender is waiting for review."),
                ui.spacer(),
                ui.button {label = "Review " .. state.channel, msg = "choose", filled = true},
            },
        }
    end,
}
```

::button[Read the docs](https://docs.moltis.org)
::button[View releases](https://github.com/moltis-org/moltis/releases)

::next Review pending senders
::next Check the last delivery
