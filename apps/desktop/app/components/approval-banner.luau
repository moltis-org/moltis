-- Cross-page pending approval banner: alerts the user when an agent is waiting
-- for permission to run a command while they are browsing another workspace
-- view, offering quick Approve, Deny, or Review in Chat actions.
-- Designed to be upstreamable directly into Moonframe's component catalog.

type Props = {
	count: number,
	command: string?,
	approve: any,
	deny: any,
	open: any,
	to: string?,
	open_to: string?,
}

return component {
	title = "Approval Banner",
	category = "Feedback",
	icon = "shield-alert",
	description = "A compact warning strip shown at the top of the workspace when an agent awaits command approval, with Approve, Deny, and Review actions.",
	when = "Above non-chat workspace pages so the user never misses a pending tool/command approval from a background agent turn.",
	props = {
		["count"] = "number of pending approvals (banner hides when <= 0)",
		["command"] = "preview of the next command waiting for approval",
		["approve"] = "message sent to approve the next command",
		["deny"] = "message sent to deny the next command",
		["open"] = "message sent to jump to the Chat review card",
		["to"] = "target mod/provider for approve/deny messages",
		["open_to"] = "target mod for the Review button (e.g. \"shell\")",
	},
	styles = {
		[".approval-banner"] = {
			background = "warning/12",
			border = "bottom",
			border_color = "warning/45",
			padding = { 6, 16 },
			gap = 10,
		},
		[".approval-banner-icon"] = { color = "warning" },
		[".approval-banner-cmd"] = {
			font = "mono",
			background = "background",
			border = true,
			border_color = "border",
			radius = 6,
			padding = { 2, 8 },
		},
	},
	example = {
		count = 1,
		command = "git status --short",
		approve = "approve",
		deny = "deny",
		open = "open",
	},
	usage = [[local approval_banner = use "approval-banner"

approval_banner {
	count = #approvals,
	command = approvals[1].command,
	approve = { answer = "main", permission = approvals[1].requestId, option = "approved" },
	deny = { answer = "main", permission = approvals[1].requestId, option = "denied" },
	to = "provider:moltis",
	open = { page = "chat" },
	open_to = "shell",
}
]],

	build = function(props: Props)
		if (props.count or 0) <= 0 then
			return nil
		end
		local label = if props.count == 1 then "Approval needed" else `{props.count} approvals needed`
		return ui.row {
			class = "approval-banner",
			align = "center",
			shrink = false,
			ui.icon { name = "shield-alert", size = "small", class = "approval-banner-icon" },
			ui.text { label, size = "small", weight = "semibold" },
			props.command and props.command ~= "" and ui.row {
				class = "approval-banner-cmd",
				max_width = 420,
				ui.text { props.command, size = "small", truncate = true },
			},
			ui.spacer(),
			props.open and ui.button {
				"Review in Chat",
				small = true,
				variant = "ghost",
				to = props.open_to,
				msg = props.open,
			},
			props.approve and ui.button {
				"Approve",
				icon = "check",
				small = true,
				variant = "primary",
				to = props.to,
				msg = props.approve,
			},
			props.deny and ui.button {
				"Deny",
				icon = "x",
				small = true,
				variant = "outline",
				to = props.to,
				msg = props.deny,
			},
		}
	end,
}
