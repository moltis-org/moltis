// Channel-bound sessions run without tools or private context and can deliver
// replies back to the external chat. The web UI must make that unmistakable
// when viewing the session and require confirmation before sending the first
// message to an active channel-bound session (and again if the destination changes).

const { expect, test } = require("../base-test");
const { createSession, navigateAndWait, waitForWsConnected } = require("../helpers");

async function captureChatSendRpc(page) {
	await page.evaluate(async () => {
		const appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
		if (!appScript) throw new Error("app module script not found");
		const appUrl = new URL(appScript.src, window.location.origin).href;
		const prefix = appUrl.slice(0, appUrl.length - "js/app.js".length);
		const state = await import(`${prefix}js/state.js`);
		const ws = state.ws;
		if (!ws) throw new Error("websocket unavailable");

		window.__capturedChatSends = [];
		const originalSend = ws.send.bind(ws);
		ws.send = (payload) => {
			let parsed = null;
			try {
				parsed = JSON.parse(payload);
			} catch (_error) {
				parsed = null;
			}
			if (parsed?.method === "chat.send") {
				window.__capturedChatSends.push(parsed);
				const resolver = state.pending[parsed.id];
				if (resolver) {
					resolver({ ok: true, payload: { runId: "test-run-1" } });
					delete state.pending[parsed.id];
				}
				return;
			}
			originalSend(payload);
		};
	});
}

function applySyntheticBindingInBrowser({ targetBinding, activeChannel, overrideKey }) {
	const store = window.__moltis_stores?.sessionStore;
	const session = store?.activeSession?.value;
	if (!session) return false;
	const originalKey = session.__syntheticOriginalKey || session.key;
	session.__syntheticOriginalKey = originalKey;
	const resolvedOverrideKey = overrideKey || store.__syntheticBinding?.overrideKey || null;
	store.__syntheticBinding = {
		originalKey,
		overrideKey: resolvedOverrideKey,
		binding: targetBinding,
		activeChannel,
	};
	if (!store.__syntheticStoreWrapped) {
		const patchEntry = (entry) => {
			const s = store.__syntheticBinding;
			if (!(s && entry && (entry.key === s.originalKey || entry.key === s.overrideKey))) return entry;
			return {
				...entry,
				key: s.overrideKey || entry.key,
				channelBinding: s.binding,
				...(s.activeChannel === undefined ? {} : { activeChannel: s.activeChannel }),
			};
		};
		const origSetAll = store.setAll.bind(store);
		store.setAll = (list) => origSetAll(Array.isArray(list) ? list.map(patchEntry) : list);
		const origUpsert = store.upsert.bind(store);
		store.upsert = (entry) => origUpsert(patchEntry(entry));
		store.__syntheticStoreWrapped = true;
	}
	session.channelBinding = targetBinding;
	if (activeChannel !== undefined) session.activeChannel = activeChannel;
	if (resolvedOverrideKey) {
		session.key = resolvedOverrideKey;
		store.activeSessionKey.value = resolvedOverrideKey;
	}
	session.dataVersion.value++;
	return true;
}

async function bindActiveSession(page, binding, options = {}) {
	await expect
		.poll(
			() =>
				page.evaluate(applySyntheticBindingInBrowser, {
					targetBinding: binding,
					activeChannel: options.activeChannel,
					overrideKey: options.overrideKey,
				}),
			{ timeout: 10_000 },
		)
		.toBe(true);
}

test.describe("Channel-bound session warning and send confirmation", () => {
	test("shows prominent warning banner and updates composer placeholder for bound sessions", async ({ page }) => {
		const pageErrors = await navigateAndWait(page, "/");
		await waitForWsConnected(page);
		await createSession(page);

		const banner = page.getByRole("status", { name: "Channel-bound session warning" });
		const chatInput = page.getByRole("textbox", { name: "Chat input", exact: true });
		await expect(banner).toHaveCount(0);
		await expect(chatInput).toHaveAttribute("placeholder", "Type a message...");

		await bindActiveSession(
			page,
			{
				channel_type: "whatsapp",
				account_id: "wa-main",
				chat_id: "12345@g.us",
			},
			{ activeChannel: true, overrideKey: "whatsapp:wa-main:12345@g.us" },
		);

		await expect(banner).toBeVisible({ timeout: 10_000 });
		await expect(banner).toContainText("Channel-bound session (whatsapp · wa-main · 12345@g.us)");
		await expect(banner).toContainText("Replies sent here will be delivered to this chat");
		await expect(banner).toContainText("without tools or private context");
		await expect(banner.getByRole("button", { name: "New private session", exact: true })).toBeVisible();
		await expect(chatInput).toHaveAttribute(
			"placeholder",
			"Message whatsapp · wa-main · 12345@g.us (replies delivered to channel)...",
		);

		// Inactive channel-bound session explains replies stay local and restores default placeholder.
		await bindActiveSession(
			page,
			{
				channel_type: "whatsapp",
				account_id: "wa-main",
				chat_id: "12345@g.us",
			},
			{ activeChannel: false },
		);
		await expect(banner).toContainText("Another session is active for this chat, so replies stay local.");
		await expect(chatInput).toHaveAttribute("placeholder", "Type a message...");

		expect(pageErrors).toEqual([]);
	});

	test("prompts for confirmation before sending and re-prompts if destination changes", async ({ page }) => {
		const pageErrors = await navigateAndWait(page, "/");
		await waitForWsConnected(page);
		await createSession(page);

		await bindActiveSession(
			page,
			{
				channel_type: "whatsapp",
				account_id: "wa-main",
				chat_id: "99999@g.us",
			},
			{ activeChannel: true },
		);
		const banner = page.getByRole("status", { name: "Channel-bound session warning" });
		await expect(banner).toBeVisible({ timeout: 10_000 });
		await expect(banner.getByRole("button", { name: "Release channel", exact: true })).toBeVisible();

		await captureChatSendRpc(page);

		const chatInput = page.getByRole("textbox", { name: "Chat input", exact: true });
		const sendBtn = page.getByRole("button", { name: "Send", exact: true });
		await chatInput.fill("Do not leak this accidentally");
		await sendBtn.click();

		// Confirmation dialog appears; cancelling keeps the draft and sends no RPC.
		const confirmBtn = page.getByRole("button", { name: "Send to channel", exact: true });
		await expect(confirmBtn).toBeVisible({ timeout: 10_000 });
		await page.getByRole("button", { name: "Cancel", exact: true }).click();
		await expect(confirmBtn).toHaveCount(0);
		await expect(chatInput).toHaveValue("Do not leak this accidentally");
		expect(await page.evaluate(() => window.__capturedChatSends.length)).toBe(0);

		// Confirming sends the message.
		await sendBtn.click();
		await expect(confirmBtn).toBeVisible({ timeout: 10_000 });
		await confirmBtn.click();

		await expect.poll(() => page.evaluate(() => window.__capturedChatSends.length)).toBe(1);

		// Rebinding the same session to a different chat destination must require confirmation again.
		await bindActiveSession(
			page,
			{
				channel_type: "whatsapp",
				account_id: "wa-main",
				chat_id: "88888@g.us",
			},
			{ activeChannel: true },
		);
		await expect(banner).toContainText("Channel-bound session (whatsapp · wa-main · 88888@g.us)");

		await chatInput.fill("Message after destination change");
		// While the stubbed first run is active the Send button is in Stop mode,
		// so submitting via Enter exercises queueing a second message after rebind.
		await chatInput.press("Enter");
		await expect(confirmBtn).toBeVisible({ timeout: 10_000 });
		await page.getByRole("button", { name: "Cancel", exact: true }).click();
		expect(await page.evaluate(() => window.__capturedChatSends.length)).toBe(1);

		expect(pageErrors).toEqual([]);
	});
});
