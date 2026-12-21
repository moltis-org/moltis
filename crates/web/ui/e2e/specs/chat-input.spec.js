const { expect, test } = require("../base-test");
const { navigateAndWait, sendRpcFromPage, waitForWsConnected, watchPageErrors } = require("../helpers");

function isNoProvidersConfiguredResponse(response) {
	// `localizeRpcError` in helpers.js replaces `error.message` with a locale
	// string (e.g. "An internal server error occurred.") and moves the original
	// backend message to `serverMessage`. Check both so the test still skips
	// when providers are unconfigured.
	const err = response?.error;
	const message = err?.serverMessage || err?.message || "";
	return (
		err?.code === "UNAVAILABLE" ||
		message.includes("no LLM providers configured") ||
		message.includes("chat not configured")
	);
}

async function waitForWsConnectedIfPossible(page) {
	await waitForWsConnected(page, 5_000).catch(() => "ignored");
}

async function setMockModels(page, models, selectedId) {
	await page.evaluate(
		async ([models, selectedId]) => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var store = await import(`${prefix}js/stores/model-store.js`);

			store.select(selectedId);
			store.setAll(models);
		},
		[models, selectedId],
	);
}

async function mockFullContextRpc(page) {
	await page.evaluate(async () => {
		var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
		if (!appScript) throw new Error("app module script not found");
		var appUrl = new URL(appScript.src, window.location.origin);
		var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
		var stateModule = await import(`${prefix}js/state.js`);
		var ws = stateModule.ws;
		if (!ws) throw new Error("websocket unavailable");

		if (!window.__origFullContextWsSend) {
			window.__origFullContextWsSend = ws.send.bind(ws);
		}
		window.__mockPromptMemoryRefreshCount = 0;
		window.__mockPromptMemoryVersion = 1;

		function mockPromptMemory() {
			return {
				mode: "frozen-at-session-start",
				snapshotActive: true,
				present: true,
				chars: window.__mockPromptMemoryVersion === 1 ? 12 : 24,
				path: window.__mockPromptMemoryVersion === 1 ? "/tmp/MEMORY-v1.md" : "/tmp/MEMORY-v2.md",
				fileSource: "root_workspace",
			};
		}

		function resolvePending(id, payload) {
			var resolver = stateModule.pending?.[id];
			if (typeof resolver !== "function") return false;
			delete stateModule.pending[id];
			resolver({ ok: true, payload });
			return true;
		}

		function handleMockPromptMemoryRpc(parsed) {
			if (parsed?.method === "chat.context") {
				return resolvePending(parsed.id, {
					session: { key: "main", messageCount: 2, model: "demo-model" },
					supportsTools: true,
					promptMemory: mockPromptMemory(),
				});
			}
			if (parsed?.method === "chat.full_context") {
				return resolvePending(parsed.id, {
					messageCount: 2,
					systemPromptChars: 42,
					totalChars: 128,
					promptMemory: mockPromptMemory(),
					messages: [
						{ role: "user", content: "How are you?" },
						{
							role: "assistant",
							content: "Doing fine.",
							tool_calls: [{ function: { name: "demo_tool", arguments: '{"hello":"world"}' } }],
						},
					],
					llmOutputs: [{ text: "assistant raw output" }],
				});
			}
			if (parsed?.method === "chat.prompt_memory.refresh") {
				window.__mockPromptMemoryRefreshCount += 1;
				window.__mockPromptMemoryVersion = 2;
				return resolvePending(parsed.id, {
					ok: true,
					sessionKey: "main",
					agentId: "main",
					snapshotCleared: true,
					promptMemory: mockPromptMemory(),
				});
			}
			return false;
		}

		ws.send = (payload) => {
			try {
				var parsed = JSON.parse(payload);
				if (handleMockPromptMemoryRpc(parsed)) {
					return;
				}
			} catch (_err) {
				// Fall through to the original sender.
			}
			return window.__origFullContextWsSend(payload);
		};
	});
}

async function getMockPromptMemoryRefreshCount(page) {
	return await page.evaluate(() => window.__mockPromptMemoryRefreshCount || 0);
}

async function waitForChatInputReady(page) {
	const chatInput = page.locator("#chatInput");
	await expect(chatInput).toBeVisible({ timeout: 15_000 });
	await expect(chatInput).toBeEnabled();
	return chatInput;
}

async function setChatSeq(page, seq) {
	await page.evaluate(async (nextSeq) => {
		var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
		if (!appScript) throw new Error("app module script not found");
		var appUrl = new URL(appScript.src, window.location.origin);
		var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
		var state = await import(`${prefix}js/state.js`);
		state.setChatSeq(nextSeq);
	}, seq);
}

async function getChatSeq(page) {
	return await page.evaluate(async () => {
		var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
		if (!appScript) throw new Error("app module script not found");
		var appUrl = new URL(appScript.src, window.location.origin);
		var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
		var state = await import(`${prefix}js/state.js`);
		return state.chatSeq;
	});
}

async function mockChatSendSync(page) {
	await page.evaluate(async () => {
		var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
		if (!appScript) throw new Error("app module script not found");
		var appUrl = new URL(appScript.src, window.location.origin);
		var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
		var stateModule = await import(`${prefix}js/state.js`);
		var ws = stateModule.ws;
		if (!ws) throw new Error("websocket unavailable");

		if (!window.__origBtwWsSend) {
			window.__origBtwWsSend = ws.send.bind(ws);
		}
		window.__btwPayloads = [];

		ws.send = (payload) => {
			try {
				var parsed = JSON.parse(payload);
				if (parsed?.method === "chat.send_sync") {
					window.__btwPayloads.push(parsed.params || {});
					var resolver = stateModule.pending?.[parsed.id];
					if (typeof resolver === "function") {
						delete stateModule.pending[parsed.id];
						resolver({ ok: true, payload: { text: "btw answer" } });
					}
					return;
				}
			} catch (_err) {
				// Fall through to original sender.
			}
			return window.__origBtwWsSend(payload);
		};
	});
}

async function getBtwPayloads(page) {
	return await page.evaluate(() => window.__btwPayloads || []);
}

async function closeFullContextIfOpen(page, modal) {
	if (!(await modal.isVisible().catch(() => false))) return;
	await page.locator("#fullContextModalCloseBtn").click();
	await expect(modal).toBeHidden({ timeout: 8_000 });
}

async function fullContextPanelState(copyBtn, copiedBtn, downloadBtn, llmOutputBtn, failedMsg) {
	if ((await copyBtn.isVisible().catch(() => false)) || (await copiedBtn.isVisible().catch(() => false))) {
		return "controls";
	}
	if ((await downloadBtn.isVisible().catch(() => false)) && (await llmOutputBtn.isVisible().catch(() => false))) {
		return "controls";
	}
	if (await failedMsg.isVisible().catch(() => false)) return "failed";
	return "loading";
}

async function openFullContextWithRetry(page) {
	const fullContextModal = page.locator("#fullContextModal");
	const toggleBtn = page.locator("#fullContextBtn");
	const panel = page.locator("#fullContextPanel");
	const copyBtn = panel.getByRole("button", { name: "Copy", exact: true });
	const copiedBtn = panel.getByRole("button", { name: "Copied!", exact: true });
	const downloadBtn = panel.getByRole("button", { name: "Download", exact: true });
	const llmOutputBtn = panel.getByRole("button", { name: "LLM output", exact: true });
	const failedMsg = panel.getByText("Failed to build context", { exact: true });

	for (let attempt = 0; attempt < 5; attempt++) {
		await waitForWsConnectedIfPossible(page);
		await closeFullContextIfOpen(page, fullContextModal);

		await expect(toggleBtn).toBeVisible({ timeout: 8_000 });
		await toggleBtn.click();
		await expect(fullContextModal).toBeVisible({ timeout: 8_000 });
		await expect(panel).toBeVisible();

		const result = await expect
			.poll(async () => await fullContextPanelState(copyBtn, copiedBtn, downloadBtn, llmOutputBtn, failedMsg), {
				timeout: 12_000,
			})
			.toBe("controls")
			.then(() => "controls")
			.catch(() => "failed");

		if (result === "controls") {
			if (await copyBtn.isVisible().catch(() => false)) return copyBtn;
			if (await copiedBtn.isVisible().catch(() => false)) return copiedBtn;
			return copyBtn;
		}
		if (result === "failed") {
			const fullContextRpc = await sendRpcFromPage(page, "chat.full_context", {});
			if (isNoProvidersConfiguredResponse(fullContextRpc)) {
				return null;
			}
		}
	}

	return false;
}

async function runClearSlashCommandWithRetry(page) {
	const chatInput = page.locator("#chatInput");
	for (let attempt = 0; attempt < 6; attempt++) {
		await waitForWsConnected(page);
		await waitForChatInputReady(page);
		await chatInput.click();
		await chatInput.fill("/clear");
		await expect(chatInput).toHaveValue("/clear");
		await chatInput.press("Enter");
		const reset = await expect
			.poll(async () => await getChatSeq(page), { timeout: 4_000 })
			.toBe(0)
			.then(() => true)
			.catch(() => false);
		if (reset) return true;
		// Recover test state so the next slash-command attempt starts cleanly.
		await sendRpcFromPage(page, "chat.clear", {});
		await setChatSeq(page, 8);
	}
	return false;
}

test.describe("Chat input and slash commands", () => {
	test.beforeEach(async ({ page }) => {
		await navigateAndWait(page, "/chats/main");
		await waitForWsConnected(page);
		await waitForChatInputReady(page);
	});

	test("chat input is visible and focusable", async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		await expect(chatInput).toBeVisible();
		await chatInput.focus();
		await expect(chatInput).toBeFocused();
	});

	test("chat.full_context reports workspace prompt truncation", async ({ page }) => {
		const originalResponse = await sendRpcFromPage(page, "agents.files.get", {
			agent_id: "main",
			path: "AGENTS.md",
		});
		const originalContent = originalResponse?.ok ? originalResponse.payload?.content || "" : "";
		const oversizedContent = `${"A".repeat(32_050)}\n`;

		try {
			const setResponse = await sendRpcFromPage(page, "agents.files.set", {
				agent_id: "main",
				path: "AGENTS.md",
				content: oversizedContent,
			});
			expect(setResponse?.ok).toBe(true);

			const fullContextRpc = await sendRpcFromPage(page, "chat.full_context", {});
			if (isNoProvidersConfiguredResponse(fullContextRpc)) {
				return;
			}
			expect(fullContextRpc?.ok).toBe(true);
			expect(fullContextRpc.payload?.truncated).toBe(true);
			expect(Array.isArray(fullContextRpc.payload?.workspaceFiles)).toBe(true);
			const agentsFile = fullContextRpc.payload.workspaceFiles.find((file) => file?.name === "AGENTS.md");
			expect(agentsFile?.truncated).toBe(true);
			expect(Number(agentsFile?.original_chars || 0)).toBeGreaterThan(32_000);

			const triggerBtn = await openFullContextWithRetry(page);
			if (triggerBtn) {
				const panel = page.locator("#fullContextPanel");
				await expect(panel).toContainText("AGENTS.md", { timeout: 10_000 });
				await expect(panel).toContainText("truncated by", { timeout: 10_000 });
			}
		} finally {
			await sendRpcFromPage(page, "agents.files.set", {
				agent_id: "main",
				path: "AGENTS.md",
				content: originalContent,
			});
		}
	});

	test("full context modal shows prompt memory status and can refresh frozen snapshots", async ({ page }) => {
		await mockFullContextRpc(page);

		const triggerBtn = await openFullContextWithRetry(page);
		expect(triggerBtn).not.toBe(false);
		if (triggerBtn === null) {
			return;
		}

		const panel = page.locator("#fullContextPanel");
		await expect(panel).toContainText("Prompt memory: Frozen at session start", { timeout: 10_000 });
		await expect(panel).toContainText("/tmp/MEMORY-v1.md", { timeout: 10_000 });

		const refreshBtn = panel.getByRole("button", { name: "Refresh memory", exact: true });
		await expect(refreshBtn).toBeVisible();
		await refreshBtn.click();

		await expect.poll(async () => await getMockPromptMemoryRefreshCount(page), { timeout: 10_000 }).toBe(1);
		await expect(panel).toContainText("/tmp/MEMORY-v2.md", { timeout: 10_000 });
	});

	test('typing "/" shows slash command menu', async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		await chatInput.focus();
		await chatInput.fill("/");

		const slashMenu = page.locator(".slash-menu");
		await expect(slashMenu).toBeVisible({ timeout: 5_000 });

		// Should have at least one menu item
		const items = slashMenu.locator(".slash-menu-item");
		await expect
			.poll(async () => await items.count(), {
				timeout: 10_000,
			})
			.toBeGreaterThan(0);
		await expect(slashMenu).toContainText("/sh");
		await expect(slashMenu).toContainText("/mode");
	});

	test("slash menu filters as user types", async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		await chatInput.focus();
		await chatInput.fill("/");

		const slashMenu = page.locator(".slash-menu");
		await expect(slashMenu).toBeVisible({ timeout: 5_000 });

		const countAll = await slashMenu.locator(".slash-menu-item").count();

		// Type more to filter
		await chatInput.fill("/cl");
		await expect
			.poll(async () => await slashMenu.locator(".slash-menu-item").count(), {
				timeout: 5_000,
			})
			.toBeLessThanOrEqual(countAll);
	});

	test("Escape dismisses slash menu", async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		await chatInput.focus();
		await chatInput.fill("/");

		const slashMenu = page.locator(".slash-menu");
		await expect(slashMenu).toBeVisible({ timeout: 5_000 });

		await page.keyboard.press("Escape");
		await expect(slashMenu).toBeHidden();
	});

	test("Shift+Enter inserts newline without sending", async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		await chatInput.focus();
		await chatInput.fill("line one");
		await page.keyboard.press("Shift+Enter");
		await page.keyboard.type("line two");

		const value = await chatInput.inputValue();
		expect(value).toContain("line one");
		expect(value).toContain("line two");
	});

	test("model selector dropdown opens and closes", async ({ page }) => {
		const modelBtn = page.locator("#modelComboBtn");
		if (await modelBtn.isVisible()) {
			await modelBtn.click();

			const dropdown = page.locator("#modelDropdown");
			await expect(dropdown).toBeVisible();

			// Close by clicking button again
			await modelBtn.click();
			await expect(dropdown).toBeHidden();
		}
	});

	test("mobile model selector dropdown is not clipped", async ({ page }) => {
		await page.setViewportSize({ width: 390, height: 844 });
		await page.waitForFunction(() => window.innerWidth === 390, { timeout: 5_000 });

		const modelBtn = page.locator("#modelComboBtn");
		await expect(modelBtn).toBeVisible();
		await modelBtn.click();

		const dropdown = page.locator("#modelDropdown");
		await expect(dropdown).toBeVisible();
		const box = await dropdown.boundingBox();
		expect(box?.height || 0).toBeGreaterThan(40);
		expect(box?.width || 0).toBeLessThanOrEqual(390);
	});

	test("model selector exposes long gateway model names", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		const modelId = "requesty/anthropic/claude-sonnet-4-20250514-thinking-extended-beta";
		const displayName = "Claude Sonnet 4 20250514 Thinking Extended Beta";
		const fullTitle = `${displayName} (${modelId})`;

		await setMockModels(page, [{ id: modelId, displayName, provider: "requesty", supportsReasoning: false }], modelId);

		await page.locator("#modelComboBtn").click();
		const dropdown = page.locator("#modelDropdown");
		await expect(dropdown).toBeVisible();

		const box = await dropdown.boundingBox();
		expect(box?.width || 0).toBeGreaterThan(360);

		const item = page.locator("#modelDropdownList .model-dropdown-item", { hasText: displayName });
		await expect(item).toHaveAttribute("title", fullTitle);
		await expect(item.locator(".model-item-label")).toHaveAttribute("title", fullTitle);
		await item.click();
		await expect(page.locator("#modelComboLabel")).toHaveAttribute("title", fullTitle);
		expect(pageErrors).toEqual([]);
	});

	test("send button is present", async ({ page }) => {
		const sendBtn = page.locator("#sendBtn");
		await expect(sendBtn).toBeVisible();
	});

	test("send button resets when chat send rejects", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var stateModule = await import(`${prefix}js/state.js`);
			var ws = stateModule.ws;
			if (!ws) throw new Error("websocket unavailable");

			var originalSend = ws.send.bind(ws);
			ws.send = (payload) => {
				var parsed = JSON.parse(payload);
				if (parsed?.method === "chat.send") {
					ws.send = originalSend;
					throw new Error("simulated chat.send transport failure");
				}
				return originalSend(payload);
			};
		});

		const chatInput = page.locator("#chatInput");
		const sendBtn = page.locator("#sendBtn");
		await chatInput.fill("hello");
		await chatInput.press("Enter");

		await expect(page.locator("#messages")).toContainText("Request failed");
		await expect(sendBtn).toHaveAttribute("data-mode", "send");
		await expect(sendBtn).toHaveAttribute("aria-label", "Send");
		expect(pageErrors).toEqual([]);
	});

	test("delayed chat.send response stays bound to its originating session", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var stateModule = await import(`${prefix}js/state.js`);
			var ws = stateModule.ws;
			if (!ws) throw new Error("websocket unavailable");

			window.__delayedChatSendId = null;
			var originalSend = ws.send.bind(ws);
			ws.send = (payload) => {
				var parsed = JSON.parse(payload);
				if (parsed?.method === "chat.send") {
					window.__delayedChatSendId = parsed.id;
					return;
				}
				return originalSend(payload);
			};
		});

		const chatInput = page.getByRole("textbox", { name: "Chat input" });
		await chatInput.fill("delayed session response");
		await chatInput.press("Enter");
		await expect.poll(() => page.evaluate(() => window.__delayedChatSendId)).not.toBeNull();

		await page.getByRole("button", { name: "+", exact: true }).click();
		await expect(page).toHaveURL(/\/chats\/session\/[0-9a-f-]+$/);

		await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var stateModule = await import(`${prefix}js/state.js`);
			var id = window.__delayedChatSendId;
			var resolver = stateModule.pending?.[id];
			if (typeof resolver !== "function") throw new Error("chat.send resolver not found");
			delete stateModule.pending[id];
			resolver({ ok: true, payload: { runId: "run-delayed-main" } });
		});

		await expect
			.poll(() =>
				page.evaluate(() => {
					var store = window.__moltis_stores.sessionStore;
					var activeKey = store.activeSessionKey.value;
					return {
						activeRunId: store.getByKey(activeKey)?.activeRunId.value || null,
						mainRunId: store.getByKey("main")?.activeRunId.value || null,
					};
				}),
			)
			.toEqual({ activeRunId: null, mainRunId: "run-delayed-main" });
		expect(pageErrors).toEqual([]);
	});

	test("delayed chat.send failure remains visible in its originating session", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var stateModule = await import(`${prefix}js/state.js`);
			var ws = stateModule.ws;
			if (!ws) throw new Error("websocket unavailable");

			window.__delayedChatSendId = null;
			var originalSend = ws.send.bind(ws);
			ws.send = (payload) => {
				var parsed = JSON.parse(payload);
				if (parsed?.method === "chat.send") {
					window.__delayedChatSendId = parsed.id;
					return;
				}
				return originalSend(payload);
			};
		});

		const failure = "Delayed send failed";
		const chatInput = page.getByRole("textbox", { name: "Chat input" });
		await chatInput.fill("message that will fail");
		await chatInput.press("Enter");
		await expect.poll(() => page.evaluate(() => window.__delayedChatSendId)).not.toBeNull();

		await page.getByRole("button", { name: "+", exact: true }).click();
		await expect(page).toHaveURL(/\/chats\/session\/[0-9a-f-]+$/);
		await page.evaluate(async (errorMessage) => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var stateModule = await import(`${prefix}js/state.js`);
			var id = window.__delayedChatSendId;
			var resolver = stateModule.pending?.[id];
			if (typeof resolver !== "function") throw new Error("chat.send resolver not found");
			delete stateModule.pending[id];
			resolver({ ok: false, error: { message: errorMessage } });
		}, failure);

		await expect
			.poll(() =>
				page.evaluate(
					(message) =>
						window.__moltis_stores.sessionStore.getByKey("main")?.sendErrors.value.includes(message) === true,
					failure,
				),
			)
			.toBe(true);
		const chatMessages = page.getByRole("log", { name: "Chat messages" });
		await expect(chatMessages.getByText(failure, { exact: true })).toHaveCount(0);
		await page.getByRole("link").and(page.locator('a[href="/chats/main"]')).click();
		await expect(page).toHaveURL(/\/chats\/main$/);
		const sendFailure = chatMessages.getByRole("alert").filter({ hasText: failure });
		await expect(sendFailure).toHaveText(failure);

		const failedRequestId = await page.evaluate(() => window.__delayedChatSendId);
		await chatInput.fill("retry after failure");
		await chatInput.press("Enter");
		await expect.poll(() => page.evaluate(() => window.__delayedChatSendId)).not.toBe(failedRequestId);
		await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var stateModule = await import(`${prefix}js/state.js`);
			var id = window.__delayedChatSendId;
			var resolver = stateModule.pending?.[id];
			if (typeof resolver !== "function") throw new Error("retry chat.send resolver not found");
			delete stateModule.pending[id];
			resolver({ ok: true, payload: { runId: "run-successful-retry" } });
		});

		await expect(sendFailure).toHaveCount(0);
		await expect
			.poll(() => page.evaluate(() => window.__moltis_stores.sessionStore.getByKey("main")?.sendErrors.value.length))
			.toBe(0);
		expect(pageErrors).toEqual([]);
	});

	test("chat composer is centered with footer controls", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		const composer = page.locator("#chatComposer");
		const queuedMessages = page.locator("#queuedMessages");
		await expect(composer).toBeVisible();
		await expect(queuedMessages).toHaveClass(/\bhidden\b/);
		await expect(page.locator("#modelCombo")).toBeVisible();
		await expect(page.locator("#attachBtn")).toBeVisible();
		await expect(page.locator("#micBtn")).toBeAttached();

		const layout = await page.evaluate(() => {
			var composerEl = document.getElementById("chatComposer");
			var tokenBarEl = document.getElementById("tokenBar");
			var rowEl = document.querySelector(".chat-input-row");
			var footerEl = document.querySelector(".chat-composer-footer");
			if (!(composerEl && tokenBarEl && rowEl && footerEl)) throw new Error("composer elements missing");
			var composerRect = composerEl.getBoundingClientRect();
			var rowRect = rowEl.getBoundingClientRect();
			var styles = window.getComputedStyle(composerEl);
			var rowStyles = window.getComputedStyle(rowEl);
			return {
				composerWidth: composerRect.width,
				rowWidth: rowRect.width,
				leftGap: composerRect.left - rowRect.left,
				rightGap: rowRect.right - composerRect.right,
				borderRadius: Number.parseFloat(styles.borderTopLeftRadius),
				footerDirection: window.getComputedStyle(footerEl).display,
				rowBackground: rowStyles.backgroundColor,
				pageBackground: window.getComputedStyle(document.body).backgroundColor,
				tokenParentClass: tokenBarEl.parentElement?.className || "",
			};
		});

		expect(layout.composerWidth).toBeLessThan(layout.rowWidth);
		expect(Math.abs(layout.leftGap - layout.rightGap)).toBeLessThanOrEqual(2);
		expect(layout.borderRadius).toBeGreaterThanOrEqual(18);
		expect(layout.footerDirection).toBe("flex");
		expect(layout.rowBackground).toBe(layout.pageBackground);
		expect(layout.tokenParentClass).toContain("chat-composer-footer");
		expect(pageErrors).toEqual([]);
	});

	test("/sh toggles command mode UI", async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		const prompt = page.locator("#chatCommandPrompt");
		const tokenBar = page.locator("#tokenBar");

		await chatInput.fill("/sh");
		await chatInput.press("Enter");
		await expect(prompt).toBeVisible();
		await expect(chatInput).toHaveAttribute("placeholder", "Run shell command…");
		await expect(tokenBar).toContainText("/sh mode");

		await chatInput.fill("/sh off");
		await chatInput.press("Enter");
		await expect(prompt).toBeHidden();
		await expect(chatInput).toHaveAttribute("placeholder", "Type a message...");
		await expect(tokenBar).not.toContainText("/sh mode");
	});

	test("/mode switches the active session mode", async ({ page }) => {
		const chatInput = page.locator("#chatInput");
		try {
			await chatInput.fill("/mode concise");
			await chatInput.press("Enter");
			await expect(page.locator("#messages")).toContainText("Mode:", { timeout: 10_000 });
			await expect
				.poll(
					async () => {
						const response = await sendRpcFromPage(page, "sessions.list", {});
						const payload = response?.payload;
						const sessions = Array.isArray(payload)
							? payload
							: Array.isArray(payload?.sessions)
								? payload.sessions
								: [];
						const main = sessions.find((session) => session?.key === "main");
						return main?.mode_id || main?.modeId || "";
					},
					{ timeout: 10_000 },
				)
				.toBe("concise");
		} finally {
			await sendRpcFromPage(page, "modes.set_session", { session_key: "main", mode_id: null });
		}
	});

	test("/btw sends an ephemeral no-tools side question", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await mockChatSendSync(page);

		const chatInput = page.locator("#chatInput");
		await chatInput.fill("/btw what changed?");
		await chatInput.press("Enter");

		await expect(page.locator("#messages")).toContainText("btw answer");
		const payloads = await getBtwPayloads(page);
		expect(payloads).toHaveLength(1);
		expect(payloads[0]).toMatchObject({
			text: "what changed?",
			_ephemeral: true,
			_tool_policy: { deny: ["*"] },
		});
		expect(pageErrors).toEqual([]);
	});

	test("command mode prefixes outgoing user message with /sh", async ({ page }) => {
		await page.evaluate(() => {
			window.__chatSendPayloads = [];
			if (window.__chatWsSpyInstalled) return;
			var originalSend = WebSocket.prototype.send;
			WebSocket.prototype.send = function (data) {
				try {
					var parsed = JSON.parse(data);
					if (parsed?.method === "chat.send") {
						window.__chatSendPayloads.push(parsed.params || {});
					}
				} catch {
					// ignore non-JSON payloads
				}
				return originalSend.call(this, data);
			};
			window.__chatWsSpyInstalled = true;
		});
		const chatInput = page.locator("#chatInput");
		await chatInput.fill("/sh");
		await chatInput.press("Enter");
		await chatInput.fill("echo hello");
		await chatInput.press("Enter");
		await expect
			.poll(
				async () =>
					await page.evaluate(() => {
						var payloads = window.__chatSendPayloads || [];
						var last = payloads[payloads.length - 1];
						return last?.text || "";
					}),
				{ timeout: 5_000 },
			)
			.toBe("/sh echo hello");
	});

	test("attaches arbitrary files with metadata", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await page.route("**/api/sessions/main/upload", async (route) => {
			const request = route.request();
			const body = request.postDataBuffer() || Buffer.alloc(0);
			await route.fulfill({
				status: 200,
				contentType: "application/json",
				body: JSON.stringify({
					ok: true,
					url: "/api/sessions/main/media/calendar.ics",
					filename: "calendar.ics",
					contentType: request.headers()["content-type"] || "text/calendar",
					size: body.length,
				}),
			});
		});
		await page.evaluate(() => {
			window.__fileAttachmentPayloads = [];
			if (window.__fileAttachmentWsSpyInstalled) return;
			var originalSend = WebSocket.prototype.send;
			WebSocket.prototype.send = function (data) {
				try {
					var parsed = JSON.parse(data);
					if (parsed?.method === "chat.send") {
						window.__fileAttachmentPayloads.push(parsed.params || {});
					}
				} catch {
					// ignore non-JSON payloads
				}
				return originalSend.call(this, data);
			};
			window.__fileAttachmentWsSpyInstalled = true;
		});

		await page.locator("#attachInput").setInputFiles({
			name: "calendar.ics",
			mimeType: "text/calendar",
			buffer: Buffer.from("BEGIN:VCALENDAR\nEND:VCALENDAR\n"),
		});
		await expect(page.locator(".media-preview-item")).toContainText("calendar.ics");
		await expect(page.locator(".media-preview-item")).toContainText("30 B");

		const previewLayout = await page.evaluate(() => {
			const composer = document.querySelector(".chat-composer");
			const strip = document.querySelector(".media-preview-strip");
			const input = document.querySelector("#chatInput");
			const messages = document.querySelector("#messages");
			if (!(composer && strip && input && messages)) return null;
			const composerRect = composer.getBoundingClientRect();
			const stripRect = strip.getBoundingClientRect();
			const inputRect = input.getBoundingClientRect();
			return {
				inComposer: composer.contains(strip),
				notInMessages: !messages.contains(strip),
				aboveInput: stripRect.bottom <= inputRect.top + 1,
				insideComposer: stripRect.top >= composerRect.top && stripRect.bottom <= composerRect.bottom,
			};
		});
		expect(previewLayout).toEqual({
			inComposer: true,
			notInMessages: true,
			aboveInput: true,
			insideComposer: true,
		});

		await page.locator("#chatInput").fill("please inspect this");
		await page.locator("#chatInput").press("Enter");
		await expect(page.locator(".document-container")).toContainText("calendar.ics");

		await expect
			.poll(
				async () =>
					await page.evaluate(() => {
						var payloads = window.__fileAttachmentPayloads || [];
						var last = payloads[payloads.length - 1];
						return last?._document_files?.[0] || null;
					}),
				{ timeout: 5_000 },
			)
			.toMatchObject({
				display_name: "calendar.ics",
				stored_filename: "calendar.ics",
				mime_type: "text/calendar",
				size_bytes: 30,
			});
		expect(pageErrors).toEqual([]);
	});

	test("delayed attachment upload does not render in a newly active session", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		let releaseUpload;
		const uploadRelease = new Promise((resolve) => {
			releaseUpload = resolve;
		});
		let markUploadStarted;
		const uploadStarted = new Promise((resolve) => {
			markUploadStarted = resolve;
		});
		await page.route("**/api/sessions/main/upload", async (route) => {
			markUploadStarted();
			await uploadRelease;
			await route.fulfill({
				status: 200,
				contentType: "application/json",
				body: JSON.stringify({
					ok: true,
					url: "/api/sessions/main/media/delayed.txt",
					filename: "delayed.txt",
					contentType: "text/plain",
					size: 15,
				}),
			});
		});
		await page.evaluate(() => {
			window.__delayedUploadPayloads = [];
			const originalSend = WebSocket.prototype.send;
			WebSocket.prototype.send = function (data) {
				try {
					const request = JSON.parse(data);
					if (request?.method === "chat.send") {
						window.__delayedUploadPayloads.push(request.params || {});
						return;
					}
				} catch {
					// Pass non-JSON WebSocket traffic through unchanged.
				}
				return originalSend.call(this, data);
			};
		});

		await page.locator("#attachInput").setInputFiles({
			name: "delayed.txt",
			mimeType: "text/plain",
			buffer: Buffer.from("delayed content"),
		});
		const message = "attachment belongs to main";
		const chatInput = page.getByRole("textbox", { name: "Chat input" });
		await chatInput.fill(message);
		await chatInput.press("Enter");
		await uploadStarted;

		await page.getByRole("button", { name: "+", exact: true }).click();
		await expect(page).toHaveURL(/\/chats\/session\/[0-9a-f-]+$/);
		await waitForWsConnected(page);
		await waitForChatInputReady(page);
		await page.locator("#attachInput").setInputFiles({
			name: "new-session.txt",
			mimeType: "text/plain",
			buffer: Buffer.from("new session attachment"),
		});
		const newSessionAttachment = page.locator(".media-preview-item").getByText("new-session.txt", { exact: true });
		await expect(newSessionAttachment).toBeVisible();
		releaseUpload();

		await expect
			.poll(() => page.evaluate(() => window.__delayedUploadPayloads.at(-1) || null))
			.toMatchObject({
				_session_key: "main",
				content: [{ type: "text", text: message }],
				_document_files: [{ display_name: "delayed.txt" }],
			});
		const chatMessages = page.getByRole("log", { name: "Chat messages" });
		await expect(chatMessages.getByText(message, { exact: true })).toHaveCount(0);
		await expect(chatMessages.getByText("delayed.txt", { exact: true })).toHaveCount(0);
		await expect(newSessionAttachment).toBeVisible();
		expect(pageErrors).toEqual([]);
	});

	test("preserves typed text when attachment upload fails", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await page.route("**/api/sessions/main/upload", async (route) => {
			await route.fulfill({
				status: 500,
				contentType: "application/json",
				body: JSON.stringify({ ok: false, error: "upload failed" }),
			});
		});

		await page.locator("#attachInput").setInputFiles({
			name: "broken.ics",
			mimeType: "text/calendar",
			buffer: Buffer.from("BEGIN:VCALENDAR\nEND:VCALENDAR\n"),
		});
		await page.locator("#chatInput").fill("do not lose this");
		await page.locator("#chatInput").press("Enter");

		await expect(page.locator(".msg.error")).toContainText("File upload failed");
		await expect(page.locator("#chatInput")).toHaveValue("do not lose this");
		await expect(page.locator(".media-preview-item")).toContainText("broken.ics");
		expect(pageErrors).toEqual([]);
	});

	test("token bar stays visible at zero usage", async ({ page }) => {
		const pageErrors = watchPageErrors(page);

		async function forceZeroUsageTokenBar() {
			return await page.evaluate(async () => {
				var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
				if (!appScript) throw new Error("app module script not found");
				var appUrl = new URL(appScript.src, window.location.origin);
				var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
				var state = await import(`${prefix}js/state.js`);
				var chatUi = await import(`${prefix}js/chat-ui.js`);
				state.setSessionTokens({ input: 0, output: 0 });
				state.setSessionCurrentInputTokens(0);
				state.setSessionCurrentContextTokens(0);
				state.setSessionContextWindow(0);
				state.setSessionToolsEnabled(true);
				state.setSessionExecMode("host");
				state.setSessionExecPromptSymbol("$");
				state.setCommandModeEnabled(false);
				chatUi.updateTokenBar();
				var bar = document.querySelector("#tokenBar");
				if (!bar) return { visible: false, text: "", hasExec: false, hasCommandMode: false };
				var text = bar.textContent || "";
				return {
					visible: window.getComputedStyle(bar).display !== "none",
					text,
					hasExec: text.includes("Execute:"),
					hasCommandMode: text.includes("/sh mode"),
				};
			});
		}

		await expect.poll(forceZeroUsageTokenBar, { timeout: 10_000 }).toEqual({
			visible: true,
			text: "0",
			hasExec: false,
			hasCommandMode: false,
		});
		expect(pageErrors).toEqual([]);
	});

	test("token bar hides empty context usage", async ({ page }) => {
		const pageErrors = watchPageErrors(page);

		await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var state = await import(`${prefix}js/state.js`);
			var chatUi = await import(`${prefix}js/chat-ui.js`);
			state.setSessionTokens({ input: 0, output: 0 });
			state.setSessionCurrentInputTokens(0);
			state.setSessionCurrentContextTokens(0);
			state.setSessionContextWindow(200000);
			state.setSessionToolsEnabled(true);
			state.setCommandModeEnabled(false);
			chatUi.updateTokenBar();
		});

		await expect(page.locator("#tokenBar")).toBeHidden();
		expect(pageErrors).toEqual([]);
	});

	test("assistant token usage formatter shows cached input counts when present", async ({ page }) => {
		const formatted = await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var helpers = await import(`${prefix}js/helpers.js`);
			return {
				cached: helpers.formatAssistantTokenUsage(12400, 320, 11800),
				uncached: helpers.formatAssistantTokenUsage(900, 45, 0),
			};
		});

		expect(formatted).toEqual({
			cached: "12.4K in (11.8K cached) / 320 out",
			uncached: "900 in / 45 out",
		});
	});

	test("token bar shows current context tokens and context used", async ({ page }) => {
		const pageErrors = watchPageErrors(page);

		await expect
			.poll(async () => {
				return await page.evaluate(async () => {
					var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
					if (!appScript) throw new Error("app module script not found");
					var appUrl = new URL(appScript.src, window.location.origin);
					var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
					var state = await import(`${prefix}js/state.js`);
					var chatUi = await import(`${prefix}js/chat-ui.js`);
					state.setSessionTokens({ input: 200000, output: 0 });
					state.setSessionCurrentInputTokens(50000);
					state.setSessionCurrentContextTokens(62000);
					state.setSessionContextWindow(200000);
					state.setSessionToolsEnabled(true);
					chatUi.updateTokenBar();
					var tokenBar = document.getElementById("tokenBar");
					return tokenBar && tokenBar.offsetParent !== null ? tokenBar.textContent || "" : "";
				});
			})
			.toBe("62.0K (31%)");

		expect(pageErrors).toEqual([]);
	});

	test("audio duration formatter handles invalid values", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		const formatted = await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var helpers = await import(`${prefix}js/helpers.js`);
			return {
				nan: helpers.formatAudioDuration(Number.NaN),
				inf: helpers.formatAudioDuration(Number.POSITIVE_INFINITY),
				short: helpers.formatAudioDuration(2.4),
			};
		});

		expect(formatted.nan).toBe("00:00");
		expect(formatted.inf).toBe("00:00");
		expect(formatted.short).toBe("00:02");
		expect(pageErrors).toEqual([]);
	});

	test("prompt button is hidden from chat header", async ({ page }) => {
		await expect(page.locator("#rawPromptBtn")).toHaveCount(0);
	});

	test("full context copy button uses small button style", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await mockFullContextRpc(page);
		const copyBtn = await openFullContextWithRetry(page);
		if (copyBtn === null) {
			await expect(
				page.locator("#fullContextPanel").getByText("Failed to build context", { exact: true }),
			).toBeVisible();
			expect(pageErrors).toEqual([]);
			return;
		}
		expect(copyBtn).not.toBe(false);
		expect(copyBtn).not.toBeNull();
		await expect(copyBtn).toBeVisible();
		await expect(copyBtn).toHaveClass(/provider-btn-sm/);

		const panel = page.locator("#fullContextPanel");
		const llmOutputBtn = panel.getByRole("button", { name: "LLM output", exact: true });
		await expect(llmOutputBtn).toBeVisible();
		await expect(llmOutputBtn).toHaveClass(/provider-btn-sm/);

		// Stub clipboard before toggling the LLM output panel so that a
		// WebSocket-triggered panel refresh between the toggle and the copy
		// click cannot reset the panel state.
		const stubbedClipboard = await page.evaluate(() => {
			window.__copiedText = null;
			try {
				if (!navigator.clipboard) return false;
				Object.defineProperty(navigator.clipboard, "writeText", {
					configurable: true,
					value: (text) => {
						window.__copiedText = text;
						return Promise.resolve();
					},
				});
				return true;
			} catch {
				return false;
			}
		});
		expect(stubbedClipboard).toBeTruthy();

		// Toggle the LLM output panel visible and immediately click copy to
		// minimize the window for a maybeRefreshFullContext() race.
		await llmOutputBtn.click();
		await expect(panel.getByRole("button", { name: "Hide LLM output", exact: true })).toBeVisible();
		const llmOutput = panel.locator("#fullContextLlmOutput");
		await expect(llmOutput).toBeVisible();
		const llmOutputText = (await llmOutput.textContent()) || "";
		expect(llmOutputText).not.toBe("");

		await panel.getByRole("button", { name: "Copy", exact: true }).click();
		const copied = await page.evaluate(() => window.__copiedText);
		expect(copied).toContain("LLM output:\n");
		expect(copied).toContain("\n\nContext:\n");
		expect(copied).toContain(llmOutputText);
		const contextMarker = "\n\nContext:\n";
		const contextIndex = copied.indexOf(contextMarker);
		expect(contextIndex).toBeGreaterThan(-1);
		const contextSection = copied.slice(contextIndex + contextMarker.length).trim();
		expect(contextSection.length).toBeGreaterThan(0);

		expect(pageErrors).toEqual([]);
	});

	test("full context download button produces .jsonl file", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await mockFullContextRpc(page);
		const copyBtn = await openFullContextWithRetry(page);
		if (copyBtn === null) {
			await expect(
				page.locator("#fullContextPanel").getByText("Failed to build context", { exact: true }),
			).toBeVisible();
			expect(pageErrors).toEqual([]);
			return;
		}
		expect(copyBtn).not.toBe(false);
		expect(copyBtn).not.toBeNull();

		const panel = page.locator("#fullContextPanel");
		const downloadBtn = panel.getByRole("button", { name: "Download", exact: true });
		await expect(downloadBtn).toBeVisible();
		await expect(downloadBtn).toHaveClass(/provider-btn-sm/);

		const downloadPromise = page.waitForEvent("download");
		await downloadBtn.click();
		const download = await downloadPromise;
		expect(download.suggestedFilename()).toMatch(/^context-.*\.jsonl$/);

		const content = await (await download.createReadStream()).toArray();
		const text = Buffer.concat(content).toString("utf-8");
		const lines = text.trim().split("\n");
		expect(lines.length).toBeGreaterThan(0);
		for (const line of lines) {
			const parsed = JSON.parse(line);
			expect(parsed).toHaveProperty("role");
		}

		expect(pageErrors).toEqual([]);
	});

	test("/clear resets client chat sequence", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await setChatSeq(page, 8);
		async function forceContextTokenBar() {
			return await page.evaluate(async () => {
				var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
				if (!appScript) throw new Error("app module script not found");
				var appUrl = new URL(appScript.src, window.location.origin);
				var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
				var state = await import(`${prefix}js/state.js`);
				var chatUi = await import(`${prefix}js/chat-ui.js`);
				state.setSessionCurrentContextTokens(62000);
				state.setSessionContextWindow(200000);
				chatUi.updateTokenBar();
				return document.querySelector("#tokenBar")?.textContent || "";
			});
		}
		await expect.poll(forceContextTokenBar, { timeout: 10_000 }).toContain("62.0K (31%)");

		const reset = await runClearSlashCommandWithRetry(page);
		expect(reset).toBeTruthy();
		await expect(page.locator("#tokenBar")).toBeHidden();
		expect(pageErrors).toEqual([]);
	});
});
