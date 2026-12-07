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

const syntheticBindingState = new WeakMap();

async function ensureSessionsRoutePatched(page) {
	if (syntheticBindingState.has(page)) return;
	syntheticBindingState.set(page, {
		originalKey: null,
		overrideKey: null,
		binding: null,
		activeChannel: undefined,
	});
	await page.route("**/api/sessions*", async (route) => {
		const response = await route.fetch();
		const state = syntheticBindingState.get(page);
		if (!(state?.originalKey && state.binding)) {
			await route.fulfill({ response });
			return;
		}
		let payload;
		try {
			payload = await response.json();
		} catch {
			await route.fulfill({ response });
			return;
		}
		const patchEntry = (entry) => {
			if (!entry || entry.key !== state.originalKey) return entry;
			const next = {
				...entry,
				key: state.overrideKey || entry.key,
				channelBinding: state.binding,
			};
			if (state.activeChannel !== undefined) {
				next.activeChannel = state.activeChannel;
			}
			return next;
		};
		if (Array.isArray(payload)) {
			payload = payload.map(patchEntry);
		} else if (payload && Array.isArray(payload.sessions)) {
			payload = { ...payload, sessions: payload.sessions.map(patchEntry) };
		}
		await route.fulfill({
			response,
			contentType: "application/json",
			body: JSON.stringify(payload),
		});
	});
}

function applySyntheticBindingInBrowser({ targetBinding, activeChannel, overrideKey }) {
	const store = window.__moltis_stores?.sessionStore;
	const session = store?.activeSession?.value;
	if (!session) return "";
	if (!session.__syntheticOriginalKey) {
		session.__syntheticOriginalKey = session.key;
	}
	const resolvedOverrideKey = overrideKey || session.__syntheticBinding?.overrideKey || null;
	session.__syntheticBinding = {
		binding: targetBinding,
		activeChannel,
		overrideKey: resolvedOverrideKey,
	};
	if (!session.__syntheticUpdateWrapped) {
		const originalUpdate = session.update.bind(session);
		session.update = (serverData) => {
			const synthetic = session.__syntheticBinding;
			const merged = synthetic ? { ...serverData, channelBinding: synthetic.binding } : serverData;
			if (synthetic && synthetic.activeChannel !== undefined) {
				merged.activeChannel = synthetic.activeChannel;
			}
			const updated = originalUpdate(merged);
			if (synthetic?.overrideKey) session.key = synthetic.overrideKey;
			return updated;
		};
		session.__syntheticUpdateWrapped = true;
	}
	session.channelBinding = targetBinding;
	if (activeChannel !== undefined) {
		session.activeChannel = activeChannel;
	}
	if (resolvedOverrideKey) {
		session.key = resolvedOverrideKey;
		store.activeSessionKey.value = resolvedOverrideKey;
	}
	session.dataVersion.value++;
	return session.__syntheticOriginalKey;
}

async function bindActiveSession(page, binding, options = {}) {
	await ensureSessionsRoutePatched(page);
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
		.not.toBe("");
	const meta = await page.evaluate(() => {
		const session = window.__moltis_stores?.sessionStore?.activeSession?.value;
		return {
			originalKey: session?.__syntheticOriginalKey || null,
			overrideKey: session?.__syntheticBinding?.overrideKey || null,
		};
	});
	syntheticBindingState.set(page, {
		originalKey: meta.originalKey,
		overrideKey: meta.overrideKey,
		binding,
		activeChannel: options.activeChannel,
	});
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
