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

function setSliderValue(page, value) {
	return page.locator("#timelineDetailSlider").evaluate((el, next) => {
		el.value = String(next);
		el.dispatchEvent(new Event("input", { bubbles: true }));
	}, value);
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

	test("chat transcript groups, collapses, and hides categories", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await navigateAndWait(page, "/chats/main");
		await page.evaluate(({ key, value }) => localStorage.setItem(key, JSON.stringify(value)), {
			key: TIMELINE_STORAGE_KEY,
			value: TIMELINE_TEST_SETTINGS,
		});
		await page.reload();
		await waitForWsConnected(page);
		await waitForChatSessionReady(page);
		await expectRpcOk(page, "chat.clear", {});
		await expect.poll(() => page.locator("#messages .msg").count(), { timeout: 10_000 }).toBe(0);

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

		await editCard.locator(".exec-prompt").click();
		await expect(editCard).not.toHaveClass(/timeline-item-collapsed/);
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
});
