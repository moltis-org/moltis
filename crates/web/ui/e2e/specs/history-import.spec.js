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
			} else if (request.method === "history.import") {
				writes.push(request.params);
				reply({ imported: 2, skipped: 0, failed: 0, memories: 1, memory_errors: 0 });
			} else server.send(message);
		});
	});
	await navigateAndWait(page, "/settings/import");
	await waitForWsConnected(page);
	const start = page.getByRole("button", { name: "Import conversations", exact: true });
	await expect(start).toBeDisabled();
	const memory = page.getByRole("checkbox", { name: "Build memory from my past messages" });
	await expect(memory).not.toBeChecked();
	await page.getByRole("button", { name: "Codex · 2", exact: true }).click();
	await memory.check();
	expect(writes).toEqual([]);
	await start.click();
	await expect(
		page.getByText("Codex · 2 imported · 0 skipped · 0 failed · 1 memory notes · 0 note errors", { exact: true }),
	).toBeVisible();
	expect(writes).toEqual([{ source: "codex", memory: true }]);
	expect(errors).toEqual([]);
});
