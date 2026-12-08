const { expect, test } = require("../base-test");
const { navigateAndWait, waitForWsConnected } = require("../helpers");

test.describe("Chat HTML sanitization", () => {
	test("preserves safe markdown formatting and strips unsafe tags and attributes", async ({ page }) => {
		const pageErrors = await navigateAndWait(page, "/");
		await waitForWsConnected(page);

		const result = await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var chatUi = await import(`${prefix}js/chat-ui.js`);
			var helpers = await import(`${prefix}js/helpers.js`);

			window.__sanitizerTriggered = false;

			var mdEl = chatUi.chatAddMsg(
				"assistant",
				helpers.renderMarkdown("Hello **world** with [safe](https://example.com) and\n\n```rust\nlet x = 1 < 2;\n```"),
				true,
			);
			var safeAnchor = mdEl.querySelector("a");
			var codeEl = mdEl.querySelector("pre.code-block code[data-lang='rust']");

			var hostileHtml = [
				"<p>before</p>",
				"<script>if (1 < 2) { window.__sanitizerTriggered = true; }</script>",
				'<img src="x" onerror="window.__sanitizerTriggered = true">',
				'<svg onload="window.__sanitizerTriggered = true"></svg>',
				'<a href="javascript:window.__sanitizerTriggered=true">bad-js</a>',
				'<a href="&#106;avascript:window.__sanitizerTriggered=true">bad-entity</a>',
				'<a href="https://example.org" target="_blank">ext-link</a>',
				"<p>after</p>",
			].join("");

			var hostileEl = chatUi.chatAddMsg("assistant", hostileHtml, true);
			var attachEl = chatUi.chatAddMsgWithImages("user", hostileHtml, []);

			var asciiTableMd = [
				"+--------+--------+",
				"| Header | <img src=x onerror=window.__sanitizerTriggered=true> |",
				"+--------+--------+",
				"| ok     | 1 < 2  |",
				"+--------+--------+",
			].join("\n");
			var tableEl = chatUi.chatAddMsg("assistant", helpers.renderMarkdown(asciiTableMd), true);

			var linkLabelPayload = helpers.renderMarkdown(
				'[<img src=x onerror=window.__sanitizerTriggered=true>](https://example.com) and ![a" onerror="window.__sanitizerTriggered=true](https://example.com/i.png)',
			);
			var linkLabelEl = chatUi.chatAddMsg("assistant", linkLabelPayload, true);

			var anchors = Array.from(hostileEl.querySelectorAll("a"));
			return {
				triggered: window.__sanitizerTriggered,
				strongText: mdEl.querySelector("strong")?.textContent || "",
				safeHref: safeAnchor?.getAttribute("href") || "",
				safeRel: safeAnchor?.getAttribute("rel") || "",
				codeText: codeEl?.textContent?.trim() || "",
				hostileScripts: hostileEl.querySelectorAll("script, img, svg").length,
				attachScripts: attachEl.querySelectorAll("script, img, svg").length,
				hostileText: hostileEl.textContent || "",
				badJsHref: anchors[0]?.getAttribute("href"),
				badEntityHref: anchors[1]?.getAttribute("href"),
				extHref: anchors[2]?.getAttribute("href"),
				extTarget: anchors[2]?.getAttribute("target"),
				extRel: anchors[2]?.getAttribute("rel"),
				tableImgs: tableEl.querySelectorAll("img").length,
				tableCells: Array.from(tableEl.querySelectorAll("th, td")).map((el) => el.textContent),
				linkLabelRawHtml: linkLabelPayload,
				linkLabelAnchorImgs: linkLabelEl.querySelectorAll("a img").length,
				linkLabelImgOnerror: linkLabelEl.querySelector("img")?.getAttribute("onerror") ?? null,
			};
		});

		expect(result.triggered).toBe(false);
		expect(result.strongText).toBe("world");
		expect(result.safeHref).toBe("https://example.com");
		expect(result.safeRel).toBe("noopener noreferrer");
		expect(result.codeText).toBe("let x = 1 < 2;");
		expect(result.hostileScripts).toBe(0);
		expect(result.attachScripts).toBe(0);
		expect(result.hostileText).toContain("before");
		expect(result.hostileText).toContain("after");
		expect(result.hostileText).not.toContain("__sanitizerTriggered");
		expect(result.badJsHref).toBeNull();
		expect(result.badEntityHref).toBeNull();
		expect(result.extHref).toBe("https://example.org");
		expect(result.extTarget).toBe("_blank");
		expect(result.extRel).toBe("noopener noreferrer");
		expect(result.tableImgs).toBe(0);
		expect(result.tableCells).toContain("<img src=x onerror=window.__sanitizerTriggered=true>");
		expect(result.tableCells).toContain("1 < 2");
		expect(result.linkLabelRawHtml).not.toContain("<img src=x");
		expect(result.linkLabelRawHtml).not.toContain('onerror="window');
		expect(result.linkLabelAnchorImgs).toBe(0);
		expect(result.linkLabelImgOnerror).toBeNull();
		expect(pageErrors).toEqual([]);
	});

	test("preserves safe markdown images, task checkboxes, ordered list starts, and full HTML entities", async ({
		page,
	}) => {
		const pageErrors = await navigateAndWait(page, "/");
		await waitForWsConnected(page);

		const result = await page.evaluate(async () => {
			var appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			if (!appScript) throw new Error("app module script not found");
			var appUrl = new URL(appScript.src, window.location.origin);
			var prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			var chatUi = await import(`${prefix}js/chat-ui.js`);
			var helpers = await import(`${prefix}js/helpers.js`);

			var md = [
				'![Chart](https://example.com/chart.png "Quarterly &mdash; Report")',
				"![Local](/api/sessions/main/media/plot.png)",
				"![BadSvg](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=)",
				"",
				"- [x] Done task",
				"- [ ] Open task",
				"",
				"3. Third item",
				"4. Fourth item",
				"",
				"Caf&eacute; &mdash; &copy; 2026 &lt;b&gt;not bold&lt;/b&gt;",
			].join("\n");

			var msgEl = chatUi.chatAddMsg("assistant", helpers.renderMarkdown(md), true);
			var linkEl = chatUi.chatAddMsg(
				"assistant",
				'<a href="https://example.com/?a=1&amp;copy=2" title="Caf&eacute; &mdash; &copy;" target="_blank">link</a><input type="text" value="nope">',
				true,
			);

			var imgs = Array.from(msgEl.querySelectorAll("img")).map((img) => ({
				src: img.getAttribute("src"),
				alt: img.getAttribute("alt"),
				title: img.getAttribute("title"),
			}));
			var checkboxes = Array.from(msgEl.querySelectorAll("input[type='checkbox']")).map((box) => ({
				disabled: box.disabled,
				checked: box.checked,
			}));
			var ol = msgEl.querySelector("ol");
			var anchor = linkEl.querySelector("a");

			return {
				imgs,
				checkboxes,
				olStart: ol?.getAttribute("start"),
				textContent: msgEl.textContent || "",
				boldCount: msgEl.querySelectorAll("b").length,
				anchorHref: anchor?.getAttribute("href"),
				anchorTitle: anchor?.getAttribute("title"),
				anchorRel: anchor?.getAttribute("rel"),
				textInputCount: linkEl.querySelectorAll("input").length,
			};
		});

		expect(result.imgs).toEqual([
			{
				src: "https://example.com/chart.png",
				alt: "Chart",
				title: "Quarterly \u2014 Report",
			},
			{
				src: "/api/sessions/main/media/plot.png",
				alt: "Local",
				title: null,
			},
		]);
		expect(result.checkboxes).toEqual([
			{ disabled: true, checked: true },
			{ disabled: true, checked: false },
		]);
		expect(result.olStart).toBe("3");
		expect(result.textContent).toContain("Caf\u00e9 \u2014 \u00a9 2026 <b>not bold</b>");
		expect(result.boldCount).toBe(0);
		expect(result.anchorHref).toBe("https://example.com/?a=1&copy=2");
		expect(result.anchorTitle).toBe("Caf\u00e9 \u2014 \u00a9");
		expect(result.anchorRel).toBe("noopener noreferrer");
		expect(result.textInputCount).toBe(0);
		expect(pageErrors).toEqual([]);
	});
});
