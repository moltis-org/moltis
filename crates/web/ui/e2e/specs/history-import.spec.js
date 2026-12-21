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
