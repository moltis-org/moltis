const { expect, test } = require("../base-test");
const {
	navigateAndWait,
	waitForWsConnected,
	waitForChatSessionReady,
	watchPageErrors,
	expectRpcOk,
} = require("../helpers");

const TIMELINE_STORAGE_KEY = "moltis-timeline";

const TIMELINE_TEST_SETTINGS = {
	detail: 0,
	custom: true,
	categories: {
		shell: { visible: true, group: true, collapse: true },
		edits: { visible: true, group: false, collapse: true },
		thinking: { visible: true, group: false, collapse: false },
		subagents: { visible: true, group: false, collapse: false },
		notices: { visible: false, group: false, collapse: false },
		"other-tools": { visible: true, group: false, collapse: false },
		commentary: { visible: true, group: false, collapse: false },
	},
};

const GROUPED_ECHO_SETTINGS = {
	detail: 3,
	custom: true,
	categories: {
		shell: { visible: true, group: true, collapse: false },
		edits: { visible: true, group: true, collapse: false },
		thinking: { visible: true, group: false, collapse: true },
		subagents: { visible: true, group: false, collapse: false },
		notices: { visible: true, group: false, collapse: false },
		"other-tools": { visible: true, group: true, collapse: false },
		commentary: { visible: true, group: true, collapse: false },
	},
};

function setSliderValue(page, value) {
	return page.locator("#timelineDetailSlider").evaluate((el, next) => {
		el.value = String(next);
		el.dispatchEvent(new Event("input", { bubbles: true }));
	}, value);
}

async function openChatWithTimelineSettings(page, settings) {
	await navigateAndWait(page, "/chats/main");
	await page.evaluate(({ key, value }) => localStorage.setItem(key, JSON.stringify(value)), {
		key: TIMELINE_STORAGE_KEY,
		value: settings,
	});
	await page.reload();
	await waitForWsConnected(page);
	await waitForChatSessionReady(page);
	await expectRpcOk(page, "chat.clear", {});
	await expect.poll(() => page.locator("#messages .msg").count(), { timeout: 10_000 }).toBe(0);
}

async function sendChatEvent(page, payload) {
	await expectRpcOk(page, "system-event", { event: "chat", payload: { sessionKey: "main", ...payload } });
}

async function sendToolCall(page, { runId, id, toolName, args, stdout }) {
	await sendChatEvent(page, {
		state: "tool_call_start",
		runId,
		toolCallId: id,
		toolName,
		arguments: args,
	});
	await sendChatEvent(page, {
		state: "tool_call_end",
		runId,
		toolCallId: id,
		toolName,
		success: true,
		result: { stdout, stderr: "", exit_code: 0 },
	});
}

test.describe("Session timeline settings", () => {
	test("settings page controls detail presets, advanced toggles, and persists", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await navigateAndWait(page, "/settings/timeline");

		await expect(page.getByRole("heading", { name: "Timeline", exact: true })).toBeVisible();
		await expect(page.locator("#timelineDetailSlider")).toBeVisible();
		await expect(page.locator(".timeline-category-row")).toHaveCount(7);
		await expect(
			page.locator(".timeline-category-row").first().locator("xpath=..").getByText("Visible", { exact: true }),
		).toBeVisible();
		await expect(page.locator("#timelineDetailCaption")).toHaveText("Full detail preset");

		const thinkingGroup = page.locator('.timeline-group-toggle[data-category="thinking"]');
		await expect(thinkingGroup).toBeDisabled();
		await expect(page.locator('.timeline-collapse-toggle[data-category="thinking"]')).toBeChecked();
		await expect(page.locator('.timeline-group-toggle[data-category="shell"]')).not.toBeChecked();

		// Move the detail slider to the "Minimal" preset.
		await setSliderValue(page, 0);
		await expect(page.locator("#timelineDetailCaption")).toHaveText("Minimal preset");
		await expect(page.locator('.timeline-group-toggle[data-category="shell"]')).toBeChecked();
		await expect(page.locator('.timeline-collapse-toggle[data-category="shell"]')).toBeChecked();
		await expect(page.locator('.timeline-collapse-toggle[data-category="commentary"]')).toBeChecked();

		// Manual toggle switches the caption to Custom and persists.
		await page.locator('.timeline-group-toggle[data-category="shell"]').uncheck();
		await expect(page.locator("#timelineDetailCaption")).toHaveText("Custom: Uses advanced settings.");
		await expect(page.locator("#timelineDetailCaption")).toHaveAttribute("data-custom", "true");

		const noticesVisibility = page.locator('.timeline-visibility-btn[data-category="notices"]');
		await expect(noticesVisibility).toHaveAttribute("aria-pressed", "true");
		await expect(noticesVisibility).toHaveAttribute("data-visible", "true");
		await noticesVisibility.click();
		await expect(noticesVisibility).toHaveAttribute("aria-pressed", "false");
		await expect(noticesVisibility).toHaveAttribute("data-visible", "false");

		const stored = await page.evaluate((key) => {
			return JSON.parse(localStorage.getItem(key) || "{}");
		}, TIMELINE_STORAGE_KEY);
		expect(stored.detail).toBe(0);
		expect(stored.custom).toBe(true);
		expect(stored.categories.shell.group).toBe(false);
		expect(stored.categories.notices.visible).toBe(false);

		// Reload and verify persistence.
		await page.reload();
		await expect(page.getByRole("heading", { name: "Timeline", exact: true })).toBeVisible();
		await expect(page.locator("#timelineDetailSlider")).toHaveValue("0");
		await expect(page.locator("#timelineDetailCaption")).toHaveText("Custom: Uses advanced settings.");
		await expect(page.locator('.timeline-visibility-btn[data-category="notices"]')).toHaveAttribute(
			"aria-pressed",
			"false",
		);
		await expect(page.locator('.timeline-visibility-btn[data-category="notices"]')).toHaveAttribute(
			"data-visible",
			"false",
		);
		await expect(page.locator('.timeline-group-toggle[data-category="shell"]')).not.toBeChecked();

		expect(pageErrors).toEqual([]);
	});

	test("settings controls stay readable at a 320px viewport", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await page.setViewportSize({ width: 320, height: 720 });
		await navigateAndWait(page, "/settings/timeline");

		await expect(page.getByRole("heading", { name: "Timeline", exact: true })).toBeVisible();
		await expect(page.locator(".timeline-category-row")).toHaveCount(7);
		for (const id of ["shell", "edits", "thinking", "subagents", "notices", "other-tools", "commentary"]) {
			const row = page.locator(`.timeline-category-row[data-category="${id}"]`);
			await expect(row).toBeVisible();
			const label = row.locator(".truncate");
			await expect(label).toBeVisible();
			const metrics = await label.evaluate((el) => ({
				clientWidth: el.clientWidth,
				scrollWidth: el.scrollWidth,
			}));
			expect(metrics.clientWidth).toBeGreaterThan(20);
			expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth + 1);
			await expect(row.locator(".timeline-visibility-btn")).toBeVisible();
			await expect(row.locator(".timeline-group-toggle")).toBeVisible();
			await expect(row.locator(".timeline-collapse-toggle")).toBeVisible();
		}
		const horizontalOverflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
		expect(horizontalOverflow).toBeLessThanOrEqual(1);

		expect(pageErrors).toEqual([]);
	});

	test("chat transcript groups, collapses, and hides categories", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await openChatWithTimelineSettings(page, TIMELINE_TEST_SETTINGS);

		// Thinking text is preserved as a reasoning disclosure on the first tool card.
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: { sessionKey: "main", state: "thinking", runId: "run-tl" },
		});
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: { sessionKey: "main", state: "thinking_text", runId: "run-tl", text: "weighing options" },
		});

		const shellCalls = [
			{ id: "tl-1", command: "ls", stdout: "file-a\n" },
			{ id: "tl-2", command: "pwd", stdout: "/workspace\n" },
		];
		for (const call of shellCalls) {
			await expectRpcOk(page, "system-event", {
				event: "chat",
				payload: {
					sessionKey: "main",
					state: "tool_call_start",
					runId: "run-tl",
					toolCallId: call.id,
					toolName: "exec",
					arguments: { command: call.command },
				},
			});
			await expectRpcOk(page, "system-event", {
				event: "chat",
				payload: {
					sessionKey: "main",
					state: "tool_call_end",
					runId: "run-tl",
					toolCallId: call.id,
					toolName: "exec",
					success: true,
					result: { stdout: call.stdout, stderr: "", exit_code: 0 },
				},
			});
		}

		// A separate Edit tool call is ungrouped and collapsed by default.
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: {
				sessionKey: "main",
				state: "tool_call_start",
				runId: "run-tl",
				toolCallId: "tl-edit-1",
				toolName: "Edit",
				arguments: { path: "notes.txt" },
			},
		});
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: {
				sessionKey: "main",
				state: "tool_call_end",
				runId: "run-tl",
				toolCallId: "tl-edit-1",
				toolName: "Edit",
				success: true,
				result: { stdout: "edited notes.txt", stderr: "", exit_code: 0 },
			},
		});

		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: { sessionKey: "main", state: "notice", message: "hidden notice" },
		});
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: {
				sessionKey: "main",
				state: "final",
				text: "Here is the answer",
				messageIndex: 999971,
				model: "test-model",
				provider: "test-provider",
				replyMedium: "text",
			},
		});

		// Shell: two consecutive calls are wrapped into one collapsed group.
		const shellGroup = page.locator('.timeline-group[data-timeline-category="shell"]');
		await expect(shellGroup).toHaveCount(1);
		await expect(shellGroup.locator(":scope > .timeline-group-summary")).toHaveText("Shell (2)");
		expect(await shellGroup.evaluate((el) => el.open)).toBe(false);
		await expect(shellGroup.locator(".timeline-group-body > .msg.exec-card")).toHaveCount(2);
		await expect(shellGroup.locator(".timeline-group-body")).toBeHidden();

		await shellGroup.locator(":scope > .timeline-group-summary").click();
		await expect(shellGroup.locator(".timeline-group-body")).toBeVisible();
		expect(await shellGroup.evaluate((el) => el.open)).toBe(true);
		await expect(shellGroup.locator(".exec-output").first()).toContainText("file-a");

		// Thinking: reasoning disclosure defaults to open and is visible.
		const reasoning = page.locator(".msg-reasoning");
		await expect(reasoning).toHaveCount(1);
		expect(await reasoning.evaluate((el) => el.open)).toBe(true);
		await expect(reasoning.locator(".msg-reasoning-body")).toContainText("weighing options");

		// Edits: ungrouped, collapsed by default, expands on prompt click.
		const editCard = page.locator('.msg.exec-card[data-timeline-category="edits"]');
		await expect(editCard).toHaveCount(1);
		await expect(editCard).toHaveClass(/timeline-item-collapsed/);
		expect(await editCard.evaluate((el) => el.parentElement?.id)).toBe("messages");
		await expect(editCard.locator(".exec-output")).toBeHidden();

		const editPrompt = editCard.locator(":scope > .exec-prompt");
		await expect(editPrompt).toHaveAttribute("role", "button");
		await expect(editPrompt).toHaveAttribute("tabindex", "0");
		await expect(editPrompt).toHaveAttribute("aria-expanded", "false");
		await editPrompt.click();
		await expect(editCard).not.toHaveClass(/timeline-item-collapsed/);
		await expect(editPrompt).toHaveAttribute("aria-expanded", "true");
		await expect(editCard.locator(".exec-output")).toContainText("edited notes.txt");

		// The prompt is keyboard operable: click collapses, Enter expands again.
		await editPrompt.click();
		await expect(editCard).toHaveClass(/timeline-item-collapsed/);
		await expect(editPrompt).toHaveAttribute("aria-expanded", "false");
		await editPrompt.focus();
		await page.keyboard.press("Enter");
		await expect(editCard).not.toHaveClass(/timeline-item-collapsed/);
		await expect(editPrompt).toHaveAttribute("aria-expanded", "true");
		await expect(editCard.locator(".exec-output")).toContainText("edited notes.txt");

		// Notices: category is hidden.
		const notice = page.locator("#messages .msg.system.system-notice");
		await expect(notice).toHaveCount(1);
		await expect(notice).toHaveClass(/timeline-category-hidden/);
		await expect(notice).toBeHidden();

		// Commentary: assistant response stays visible and expanded.
		const assistant = page.locator("#messages .msg.assistant").filter({ hasText: "Here is the answer" });
		await expect(assistant).toBeVisible();
		await expect(assistant).not.toHaveClass(/timeline-item-collapsed/);

		expect(pageErrors).toEqual([]);
	});

	test("collapsed messages are keyboard accessible and search reveals hidden matches", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await openChatWithTimelineSettings(page, { detail: 0, custom: false });

		await sendToolCall(page, {
			runId: "run-search",
			id: "tl-search-1",
			toolName: "exec",
			args: { command: "echo search" },
			stdout: "shell-output-needle",
		});
		await sendChatEvent(page, {
			state: "final",
			runId: "run-search",
			text: "answer-needle body",
			messageIndex: 999972,
			model: "test-model",
			provider: "test-provider",
			replyMedium: "text",
		});

		const shellGroup = page.locator('.timeline-group[data-timeline-category="shell"]');
		await expect(shellGroup).toHaveCount(1);
		expect(await shellGroup.evaluate((el) => el.open)).toBe(false);

		const assistant = page.locator("#messages .msg.assistant").filter({ hasText: "answer-needle body" });
		await expect(assistant).toHaveClass(/timeline-item-collapsed/);

		// Search highlighting expands a collapsed matched message.
		await page.evaluate(() => {
			const chatUi = window.__moltis_modules["chat-ui"];
			const target = Array.from(document.querySelectorAll("#messages .msg.assistant")).find((node) =>
				(node.textContent || "").includes("answer-needle body"),
			);
			chatUi.highlightAndScroll([target], 0, "answer-needle");
		});
		await expect(assistant).not.toHaveClass(/timeline-item-collapsed/);
		await expect(assistant.locator("mark.search-term-highlight").first()).toBeVisible();

		// Search highlighting a tool card inside a closed group opens the group.
		await page.evaluate(() => {
			const chatUi = window.__moltis_modules["chat-ui"];
			const card = document.querySelector('.timeline-group[data-timeline-category="shell"] .msg.exec-card');
			chatUi.highlightAndScroll([card], 0, "shell-output-needle");
		});
		expect(await shellGroup.evaluate((el) => el.open)).toBe(true);
		await expect(shellGroup.locator(".exec-output").first()).toBeVisible();
		await expect(shellGroup.locator("mark.search-term-highlight").first()).toBeVisible();

		// Collapsed notices render a real button and expand via keyboard.
		await sendChatEvent(page, { state: "notice", message: "notice keyboard text" });
		const notice = page.locator("#messages .msg.system.system-notice").filter({ hasText: "notice keyboard text" });
		await expect(notice).toHaveClass(/timeline-item-collapsed/);
		const noticeToggle = notice.locator(":scope > .timeline-item-toggle");
		await expect(noticeToggle).toBeVisible();
		await expect(noticeToggle).toHaveText("Show notice");
		await expect(noticeToggle).toHaveAttribute("aria-expanded", "false");
		await noticeToggle.focus();
		await page.keyboard.press("Space");
		await expect(notice).not.toHaveClass(/timeline-item-collapsed/);
		await expect(noticeToggle).toBeHidden();
		expect(await notice.evaluate((el) => getComputedStyle(el).fontSize)).not.toBe("0px");

		expect(pageErrors).toEqual([]);
	});

	test("preserves transcript order while the new-messages indicator is visible", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await openChatWithTimelineSettings(page, { detail: 0, custom: false });

		await page.evaluate(() => {
			const box = document.getElementById("messages");
			const filler = document.createElement("div");
			filler.className = "msg assistant scroll-filler";
			filler.style.minHeight = "2400px";
			filler.style.flexShrink = "0";
			box.appendChild(filler);
			box.scrollTop = 0;
		});
		await expect
			.poll(() =>
				page.evaluate(() => {
					const box = document.getElementById("messages");
					return box.scrollHeight - box.scrollTop - box.clientHeight;
				}),
			)
			.toBeGreaterThan(500);

		await sendToolCall(page, {
			runId: "run-order",
			id: "order-1",
			toolName: "exec",
			args: { command: "first" },
			stdout: "first\n",
		});
		await sendChatEvent(page, { state: "notice", message: "middle notice" });
		await sendToolCall(page, {
			runId: "run-order",
			id: "order-2",
			toolName: "exec",
			args: { command: "second" },
			stdout: "second\n",
		});

		await expect(page.locator("#messages > .new-content-indicator")).toHaveCount(1);
		const order = await page.evaluate(() => {
			const box = document.getElementById("messages");
			return Array.from(box.children)
				.map((el) => {
					if (el.classList.contains("timeline-group")) {
						return `group:${el.getAttribute("data-timeline-category")}`;
					}
					if (el.classList.contains("new-content-indicator")) return "indicator";
					if (el.classList.contains("system-notice")) return "notice";
					if (el.classList.contains("msg")) return "other";
					return `tag:${el.tagName}`;
				})
				.filter((entry) => entry !== "other" && !entry.startsWith("tag:"));
		});
		expect(order).toEqual(["group:shell", "notice", "group:shell", "indicator"]);

		expect(pageErrors).toEqual([]);
	});

	test("removing a streamed tool-output echo drops the empty commentary group", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await openChatWithTimelineSettings(page, GROUPED_ECHO_SETTINGS);

		await sendToolCall(page, {
			runId: "run-echo",
			id: "tl-echo-1",
			toolName: "exec",
			args: { command: "echo echoed-output" },
			stdout: "echoed-output",
		});
		await sendChatEvent(page, { state: "delta", runId: "run-echo", text: "echoed-output" });
		await expect(page.locator('.timeline-group[data-timeline-category="commentary"]')).toHaveCount(1);

		await sendChatEvent(page, {
			state: "final",
			runId: "run-echo",
			text: "echoed-output",
			messageIndex: 999975,
			model: "test-model",
			provider: "test-provider",
			replyMedium: "text",
		});

		await expect(page.locator(".timeline-group")).toHaveCount(1);
		await expect(page.locator('.timeline-group[data-timeline-category="commentary"]')).toHaveCount(0);
		await expect(page.locator("#messages .msg.assistant")).toHaveCount(0);
		const shellGroup = page.locator('.timeline-group[data-timeline-category="shell"]');
		await expect(shellGroup.locator(".msg.exec-card .msg-model-footer")).toContainText("test-model");
		await expect(shellGroup.locator(".msg.exec-card .msg-model-footer time.msg-footer-time")).toHaveCount(1);

		expect(pageErrors).toEqual([]);
	});

	test("collapsed streamed replies keep their expand toggle through delta, final, and abort", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await openChatWithTimelineSettings(page, { detail: 0, custom: false });

		const assistants = page.locator("#messages .msg.assistant");
		await sendChatEvent(page, { state: "delta", runId: "run-stream-final", text: "streaming " });
		await expect(assistants).toHaveCount(1);
		const streamed = assistants.first();
		await expect(streamed).toHaveClass(/timeline-item-collapsed/);
		const streamedToggle = streamed.locator(":scope > .timeline-item-toggle");
		await expect(streamedToggle).toBeVisible();
		await expect(streamedToggle).toHaveText("Show message");

		// A second delta replaces the reply's children; the toggle must survive.
		await sendChatEvent(page, { state: "delta", runId: "run-stream-final", text: "reply body" });
		await expect(streamedToggle).toBeVisible();
		await expect(streamedToggle).toHaveAttribute("aria-expanded", "false");
		await streamedToggle.click();
		await expect(streamed).not.toHaveClass(/timeline-item-collapsed/);
		await expect(streamed).toContainText("streaming reply body");
		await expect(streamedToggle).toBeHidden();
		await sendChatEvent(page, {
			state: "final",
			runId: "run-stream-final",
			text: "streaming reply body",
			messageIndex: 999989,
			model: "test-model",
			provider: "test-provider",
			replyMedium: "text",
		});

		// Final replaces the streamed content again and keeps the toggle attached.
		await sendChatEvent(page, { state: "delta", runId: "run-stream-done", text: "final streamed text" });
		const finalMessage = assistants.filter({ hasText: "final streamed text" });
		await expect(finalMessage).toHaveCount(1);
		const finalToggle = finalMessage.locator(":scope > .timeline-item-toggle");
		await expect(finalToggle).toBeVisible();
		await sendChatEvent(page, {
			state: "final",
			runId: "run-stream-done",
			text: "final streamed text",
			messageIndex: 999991,
			model: "test-model",
			provider: "test-provider",
			replyMedium: "text",
		});
		await expect(finalMessage).toHaveClass(/timeline-item-collapsed/);
		await expect(finalToggle).toBeVisible();
		await expect(finalToggle).toHaveAttribute("aria-expanded", "false");
		await finalToggle.click();
		await expect(finalMessage).toContainText("final streamed text");
		await expect(finalMessage.locator(".msg-model-footer")).toContainText("test-model");

		// Aborted partial replies also restore the toggle after replacing content.
		await sendChatEvent(page, { state: "delta", runId: "run-stream-abort", text: "aborted partial text" });
		const abortedMessage = assistants.filter({ hasText: "aborted partial text" });
		await expect(abortedMessage).toHaveCount(1);
		const abortToggle = abortedMessage.locator(":scope > .timeline-item-toggle");
		await expect(abortToggle).toBeVisible();
		await sendChatEvent(page, {
			state: "aborted",
			runId: "run-stream-abort",
			messageIndex: 999992,
			partialMessage: { content: "aborted partial text" },
		});
		await expect(abortedMessage).toHaveClass(/timeline-item-collapsed/);
		await expect(abortToggle).toBeVisible();
		await expect(abortToggle).toHaveAttribute("aria-expanded", "false");
		await abortToggle.click();
		await expect(abortedMessage).toContainText("aborted partial text");

		expect(pageErrors).toEqual([]);
	});

	test("copied replies omit the timeline toggle label", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await openChatWithTimelineSettings(page, { detail: 0, custom: false });

		await sendChatEvent(page, {
			state: "user_message",
			text: "user prompt",
			messageIndex: 999993,
			seq: 999,
		});
		await expect(page.locator("#messages .msg.user")).toContainText("user prompt");
		await sendChatEvent(page, { state: "delta", runId: "run-copy-toggle", text: "collapsed answer" });
		const assistant = page.locator("#messages .msg.assistant").filter({ hasText: "collapsed answer" });
		await expect(assistant).toHaveCount(1);
		await expect(assistant).toHaveClass(/timeline-item-collapsed/);
		const toggle = assistant.locator(":scope > .timeline-item-toggle");
		await expect(toggle).toBeVisible();
		await toggle.click();
		await expect(assistant).not.toHaveClass(/timeline-item-collapsed/);
		await expect(toggle).toBeHidden();

		const copied = await page.evaluate(() => {
			const box = document.getElementById("messages");
			const range = document.createRange();
			range.selectNodeContents(box);
			const selection = window.getSelection();
			selection.removeAllRanges();
			selection.addRange(range);
			const event = new Event("copy", { bubbles: true, cancelable: true });
			let text = "";
			Object.defineProperty(event, "clipboardData", {
				value: {
					setData: (_type, value) => {
						text = value;
					},
				},
			});
			box.dispatchEvent(event);
			return { text, defaultPrevented: event.defaultPrevented };
		});
		expect(copied.defaultPrevented).toBe(true);
		expect(copied.text).toContain("You:\nuser prompt");
		expect(copied.text).toContain("Assistant:\n");
		expect(copied.text).toContain("collapsed answer");
		expect(copied.text).not.toContain("Show message");

		expect(pageErrors).toEqual([]);
	});
});
