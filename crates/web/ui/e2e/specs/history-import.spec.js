const { expect, test } = require("../base-test");
const { navigateAndWait, waitForWsConnected, watchPageErrors } = require("../helpers");

test("conversation import keeps source and memory consent separate", async ({ page }) => {
	const errors = watchPageErrors(page);
	const writes = [];
	// Hold the socket closed until the import page mounts. A one-shot scan on
	// mount would fail here and leave the conversation picker missing.
	await page.routeWebSocket("**/ws/chat", async (socket) => {
		await page.getByRole("checkbox", { name: "Include Files", exact: true }).waitFor();
		const server = socket.connectToServer();
		socket.onMessage((message) => {
			const request = JSON.parse(message);
			const reply = (payload) => socket.send(JSON.stringify({ type: "res", id: request.id, ok: true, payload }));
			if (request.method === "history.scan") {
				reply({
					sources: [
						{ source: "codex", title: "Codex", count: 2 },
						{ source: "claude", title: "Claude Code", count: 1 },
					],
				});
			} else if (request.method === "history.preview") {
				reply({
					chats: [
						{ key: "a", revision: "v1", title: "Tea preferences", messages: 2, existing: false },
						{ key: "b", revision: "v2", title: "Private chat", messages: 4, existing: true },
					],
					failed: 0,
					skipped: 0,
					next: null,
				});
			} else if (request.method === "history.remember") {
				writes.push(request.params);
				reply({ memories: 1, memory_errors: 0, skipped: 0 });
			} else if (request.method === "history.import") {
				writes.push(request.params);
				reply({
					imported: 1,
					skipped: 0,
					failed: 0,
					memories: 0,
					memory_errors: 0,
					suggestions: [
						{ id: "tea", key: "a", title: "Tea preferences", category: "About you", text: "I prefer tea", mentions: 2 },
						{ id: "work", key: "a", title: "Tea preferences", category: "Workflow", text: "I use Vim", mentions: 1 },
					],
				});
			} else server.send(message);
		});
	});
	await navigateAndWait(page, "/settings/import");
	await waitForWsConnected(page);
	const start = page.getByRole("button", { name: "Import conversations", exact: true });
	await expect(start).toBeDisabled();
	const memory = page.getByRole("checkbox", { name: "Suggest memories from my messages" });
	await expect(memory).not.toBeChecked();
	await page.getByRole("button", { name: "Codex · 2", exact: true }).click();
	await page.getByRole("button", { name: "Choose chats", exact: true }).click();
	const chat = page.getByRole("checkbox", { name: /Tea preferences/ });
	await expect(chat).not.toBeChecked();
	await expect(start).toBeDisabled();
	await chat.check();
	await memory.check();
	expect(writes).toEqual([]);
	await start.click();
	await expect(page.getByText("Codex · 1 imported · 0 skipped", { exact: true })).toBeVisible();
	expect(writes).toEqual([
		{ source: "codex", memory: false, review: { suggest: true, recent: false, selection: { a: "v1" } } },
	]);
	const save = page.getByRole("button", { name: "Save selected memories" });
	await expect(save).toBeDisabled();
	await page.getByRole("checkbox", { name: "Remember I prefer tea" }).check();
	await page.getByRole("textbox", { name: "Edit About you" }).fill("I prefer green tea");
	await save.click();
	await expect(page.getByText("1 saved · 0 already saved", { exact: true })).toBeVisible();
	await page.getByRole("button", { name: "Skip remaining" }).click();
	expect(writes.slice(1)).toEqual([{ items: [{ id: "tea", key: "a", text: "I prefer green tea" }] }]);
	expect(errors).toEqual([]);
});

test("review pages preserve edits and retry only outstanding batches across sources", async ({ page }) => {
	const errors = watchPageErrors(page);
	const batches = [];
	await page.routeWebSocket("**/ws/chat", async (socket) => {
		const server = socket.connectToServer();
		socket.onMessage((message) => {
			const request = JSON.parse(message);
			const reply = (payload) => socket.send(JSON.stringify({ type: "res", id: request.id, ok: true, payload }));
			if (request.method === "history.scan") {
				reply({
					sources: [
						{ source: "codex", title: "Codex", count: 35 },
						{ source: "claude", title: "Claude Code", count: 35 },
					],
				});
			} else if (request.method === "history.import") {
				const source = request.params.source;
				const suggestions = Array.from({ length: 35 }, (_, index) => ({
					id: `${source}-${index}`,
					key: `chat-${source}-${index}`,
					title: "Work habits",
					category: source === "codex" ? "Projects" : "Workflow",
					text: `I use tool ${source} ${index}`,
					mentions: 1,
				}));
				reply({ imported: 35, skipped: 0, failed: 0, memory_errors: 0, suggestions });
			} else if (request.method === "history.remember") {
				batches.push(request.params.items);
				if (batches.length === 2) {
					socket.send(
						JSON.stringify({ type: "res", id: request.id, ok: false, error: { message: "Failed second batch" } }),
					);
				} else reply({ memories: request.params.items.length, skipped: 0, memory_errors: 0 });
			} else server.send(message);
		});
	});
	await navigateAndWait(page, "/settings/import");
	await waitForWsConnected(page);
	const review = page.getByRole("group", { name: "Conversation history" });
	const button = (name) => review.getByRole("button", { name, exact: true });
	await button("Codex · 35").click();
	await button("Claude Code · 35").click();
	await review.getByRole("checkbox", { name: "Suggest memories from my messages" }).check();
	await button("Import conversations").click();
	await expect(button("Save selected memories (0)")).toBeDisabled();
	await expect(review.getByRole("checkbox")).toHaveCount(5);
	await button("Workflow · 35").click();
	await button("Next").click();
	await review.getByRole("textbox", { name: "Edit Workflow" }).first().fill("I use a laptop");
	await button("Select page").click();
	await button("Selected · 5").click();
	await expect(review.getByRole("checkbox", { name: "Remember I use a laptop" })).toBeChecked();
	await button("Clear page").click();
	await expect(review.getByText("No memories selected yet.", { exact: true })).toBeVisible();
	await button("All · 70").click();
	for (let number = 1; number <= 14; number++) {
		await expect(review.getByText(`Page ${number} of 14`, { exact: true })).toBeVisible();
		await button("Select page").click();
		if (number < 14) await button("Next").click();
	}
	expect(batches).toEqual([]);
	await button("Save selected memories (70)").click();
	await expect(review.getByText("Failed second batch", { exact: true })).toBeVisible();
	await expect(button("Selected · 6")).toHaveAttribute("aria-pressed", "true");
	await button("Save selected memories (6)").click();
	await expect(review.getByText("6 saved · 0 already saved", { exact: true })).toBeVisible();
	expect(batches.map((items) => items.length)).toEqual([64, 6, 6]);
	expect(batches[1]).toEqual(batches[2]);
	expect(batches[0]).toContainEqual({ id: "claude-5", key: "chat-claude-5", text: "I use a laptop" });
	expect(errors).toEqual([]);
});
