// ── Chat UI ─────────────────────────────────────────────────

import { decodeHTML, decodeHTMLAttribute } from "entities/lib/decode.js";
import { formatTokens, parseErrorMessage, renderDocument, sendRpc, updateCountdown } from "./helpers";
import { defaultChatInputPlaceholder } from "./sessions/channel-binding";
import * as S from "./state";
import { sessionStore } from "./stores/session-store";
import { appendChatElement, appendTimelineItem, decorateReasoningDisclosure, expandTimelineItem } from "./timeline";

interface ErrorCardData {
	icon?: string;
	title: string;
	detail?: string;
	provider?: string;
	resetsAt?: number | null;
}

interface ImageAttachment {
	dataUrl: string;
	name: string;
}

export interface DocumentAttachment {
	display_name: string;
	stored_filename: string;
	mime_type: string;
	size_bytes?: number;
	url?: string;
}

const ALLOWED_MARKDOWN_TAGS = new Set([
	"a",
	"blockquote",
	"br",
	"code",
	"del",
	"div",
	"em",
	"h1",
	"h2",
	"h3",
	"h4",
	"h5",
	"h6",
	"hr",
	"img",
	"input",
	"li",
	"ol",
	"p",
	"pre",
	"s",
	"span",
	"strong",
	"table",
	"tbody",
	"td",
	"th",
	"thead",
	"tr",
	"ul",
]);
const VOID_MARKDOWN_TAGS = new Set(["br", "hr", "img", "input"]);
const DROP_CONTENT_TAGS = new Set(["embed", "iframe", "object", "script", "style", "template"]);
const ALLOWED_MARKDOWN_ATTRS = new Set([
	"align",
	"alt",
	"checked",
	"class",
	"colspan",
	"data-lang",
	"disabled",
	"href",
	"rel",
	"rowspan",
	"src",
	"start",
	"target",
	"title",
	"type",
]);
const MAX_HTML_NESTING_DEPTH = 64;

function findTagEnd(html: string, start: number): number {
	let quote: string | null = null;
	for (let i = start + 1; i < html.length; i++) {
		const ch = html[i];
		if (quote !== null) {
			if (ch === quote) quote = null;
			continue;
		}
		if (ch === '"' || ch === "'") {
			quote = ch;
		} else if (ch === ">") {
			return i;
		}
	}
	return -1;
}

function skipWhitespace(raw: string, start: number): number {
	let i = start;
	while (i < raw.length && /\s/.test(raw[i])) i++;
	return i;
}

function readAttrValue(raw: string, start: number): { value: string; next: number } {
	let i = skipWhitespace(raw, start);
	if (raw[i] === '"' || raw[i] === "'") {
		const quote = raw[i++];
		const valStart = i;
		while (i < raw.length && raw[i] !== quote) i++;
		const value = decodeHTMLAttribute(raw.slice(valStart, i));
		return { value, next: i < raw.length ? i + 1 : i };
	}
	const valStart = i;
	while (i < raw.length && !/\s/.test(raw[i])) i++;
	return { value: decodeHTMLAttribute(raw.slice(valStart, i)), next: i };
}

function parseTagAttributes(raw: string): Array<[string, string]> {
	const attrs: Array<[string, string]> = [];
	let i = 0;
	while (i < raw.length) {
		i = skipWhitespace(raw, i);
		if (i >= raw.length) break;
		const nameStart = i;
		while (i < raw.length && !/[\s=/]/.test(raw[i])) i++;
		const name = raw.slice(nameStart, i).toLowerCase();
		if (!name) {
			i++;
			continue;
		}
		i = skipWhitespace(raw, i);
		let value = "";
		if (raw[i] === "=") {
			const parsed = readAttrValue(raw, i + 1);
			value = parsed.value;
			i = parsed.next;
		}
		attrs.push([name, value]);
	}
	return attrs;
}

function stripAsciiControlAndWhitespace(input: string): string {
	let normalized = "";
	for (let i = 0; i < input.length; i++) {
		const code = input.charCodeAt(i);
		if (code > 0x20 && code !== 0x7f) normalized += input[i];
	}
	return normalized;
}

function isSafeLinkHref(href: string): boolean {
	// Strip ASCII control characters and whitespace before checking the scheme so
	// obfuscated protocols (e.g. control-char-prefixed javascript:) are rejected.
	const normalized = stripAsciiControlAndWhitespace(href);
	return /^(https?:|mailto:|#)/i.test(normalized);
}

function isSafeImageSrc(src: string): boolean {
	const normalized = stripAsciiControlAndWhitespace(src);
	if (/^https?:\/\//i.test(normalized)) return true;
	if (normalized.startsWith("/") && !normalized.startsWith("//")) return true;
	if (/^data:image\//i.test(normalized) && !/^data:image\/svg/i.test(normalized)) return true;
	return false;
}

function applyAnchorAttribute(el: HTMLElement, name: string, value: string): void {
	if (name === "href") {
		const trimmed = value.trim();
		if (isSafeLinkHref(trimmed)) el.setAttribute("href", trimmed);
	} else if (name === "target" && value === "_blank") {
		el.setAttribute("target", "_blank");
	} else if (name === "rel" || name === "title") {
		el.setAttribute(name, value);
	}
}

function applyCellAttribute(el: HTMLElement, name: string, value: string): void {
	if ((name === "colspan" || name === "rowspan") && /^\d+$/.test(value)) {
		el.setAttribute(name, value);
	} else if (name === "align" && (value === "left" || value === "center" || value === "right")) {
		el.setAttribute("align", value);
	}
}

function applySingleAttribute(el: HTMLElement, tag: string, name: string, value: string): void {
	if (!ALLOWED_MARKDOWN_ATTRS.has(name)) return;
	if (name === "class") {
		el.setAttribute("class", value);
	} else if (name === "data-lang" && tag === "code") {
		el.setAttribute("data-lang", value);
	} else if (name === "start" && tag === "ol" && /^-?\d+$/.test(value)) {
		el.setAttribute("start", value);
	} else if (tag === "a") {
		applyAnchorAttribute(el, name, value);
	} else if (tag === "td" || tag === "th") {
		applyCellAttribute(el, name, value);
	}
}

function createSafeImageElement(attrs: Array<[string, string]>): HTMLElement | null {
	let safeSrc: string | null = null;
	let alt = "";
	let title: string | null = null;
	let className: string | null = null;
	for (const [name, value] of attrs) {
		if (name === "src") {
			const trimmed = value.trim();
			if (isSafeImageSrc(trimmed)) safeSrc = trimmed;
		} else if (name === "alt") {
			alt = value;
		} else if (name === "title") {
			title = value;
		} else if (name === "class") {
			className = value;
		}
	}
	if (!safeSrc) return null;
	const img = document.createElement("img");
	img.setAttribute("src", safeSrc);
	img.setAttribute("alt", alt);
	if (title !== null) img.setAttribute("title", title);
	if (className !== null) img.setAttribute("class", className);
	return img;
}

function createSafeTaskCheckbox(attrs: Array<[string, string]>): HTMLElement | null {
	let isCheckbox = false;
	let checked = false;
	let className: string | null = null;
	for (const [name, value] of attrs) {
		if (name === "type" && value.trim().toLowerCase() === "checkbox") {
			isCheckbox = true;
		} else if (name === "checked") {
			checked = true;
		} else if (name === "class") {
			className = value;
		}
	}
	if (!isCheckbox) return null;
	const input = document.createElement("input");
	input.setAttribute("type", "checkbox");
	input.setAttribute("disabled", "");
	if (checked) input.setAttribute("checked", "");
	if (className !== null) input.setAttribute("class", className);
	return input;
}

function applyAllowedAttributes(el: HTMLElement, tag: string, attrs: Array<[string, string]>): void {
	for (const [name, value] of attrs) {
		applySingleAttribute(el, tag, name, value);
	}
	if (tag === "a" && el.getAttribute("target") === "_blank") {
		el.setAttribute("rel", "noopener noreferrer");
	}
}

function appendText(stack: HTMLElement[], rawText: string): void {
	if (!rawText) return;
	stack[stack.length - 1].appendChild(document.createTextNode(decodeHTML(rawText)));
}

function popTagFromStack(stack: HTMLElement[], tag: string): void {
	for (let idx = stack.length - 1; idx >= 1; idx--) {
		if (stack[idx].tagName.toLowerCase() === tag) {
			stack.length = idx;
			return;
		}
	}
}

function skipDroppedTagBody(html: string, cursor: number, dropTag: string): { next: number; closed: boolean } {
	const closeRe = new RegExp(`<\\/\\s*${dropTag}\\s*>`, "gi");
	closeRe.lastIndex = cursor;
	const match = closeRe.exec(html);
	if (!match) return { next: html.length, closed: false };
	return { next: match.index + match[0].length, closed: true };
}

function createAllowedElement(tag: string, rawAttrs: string): HTMLElement | null {
	const attrs = rawAttrs.trim() ? parseTagAttributes(rawAttrs) : [];
	if (tag === "img") return createSafeImageElement(attrs);
	if (tag === "input") return createSafeTaskCheckbox(attrs);
	const el = document.createElement(tag);
	applyAllowedAttributes(el, tag, attrs);
	return el;
}

function handleOpenTag(stack: HTMLElement[], inner: string): { matched: boolean; dropTag: string | null } {
	const openMatch = /^([a-zA-Z][a-zA-Z0-9-]*)([\s/][\s\S]*)?$/.exec(inner);
	if (!openMatch) return { matched: false, dropTag: null };
	const tag = openMatch[1].toLowerCase();
	const trimmedRight = (openMatch[2] || "").trimEnd();
	const selfClosing = trimmedRight.endsWith("/");
	const attrChunk = selfClosing ? trimmedRight.slice(0, -1) : trimmedRight;

	if (DROP_CONTENT_TAGS.has(tag)) {
		return { matched: true, dropTag: selfClosing ? null : tag };
	}
	if (!ALLOWED_MARKDOWN_TAGS.has(tag)) return { matched: true, dropTag: null };

	const el = createAllowedElement(tag, attrChunk);
	if (!el) return { matched: true, dropTag: null };
	stack[stack.length - 1].appendChild(el);
	if (!(selfClosing || VOID_MARKDOWN_TAGS.has(tag)) && stack.length < MAX_HTML_NESTING_DEPTH) {
		stack.push(el);
	}
	return { matched: true, dropTag: null };
}

function processTagAt(html: string, lt: number, stack: HTMLElement[]): { next: number; dropTag: string | null } {
	if (html.startsWith("<!--", lt)) {
		const commentEnd = html.indexOf("-->", lt + 4);
		return { next: commentEnd === -1 ? html.length : commentEnd + 3, dropTag: null };
	}

	const gt = findTagEnd(html, lt);
	if (gt === -1) {
		appendText(stack, html.slice(lt));
		return { next: html.length, dropTag: null };
	}

	const inner = html.slice(lt + 1, gt);
	const closeMatch = /^\/\s*([a-zA-Z][a-zA-Z0-9-]*)\s*$/.exec(inner);
	if (closeMatch) {
		popTagFromStack(stack, closeMatch[1].toLowerCase());
		return { next: gt + 1, dropTag: null };
	}

	const opened = handleOpenTag(stack, inner);
	if (!opened.matched) {
		appendText(stack, "<");
		return { next: lt + 1, dropTag: null };
	}
	return { next: gt + 1, dropTag: opened.dropTag };
}

/**
 * Render allowlisted HTML markup into `target` using only safe DOM construction
 * APIs (`createElement`, `createTextNode`, `setAttribute`) without `innerHTML`.
 */
export function appendSanitizedHtml(target: HTMLElement, html: string): void {
	if (!html) return;
	const stack: HTMLElement[] = [target];
	let dropTag: string | null = null;
	let cursor = 0;

	while (cursor < html.length) {
		if (dropTag !== null) {
			const skipped = skipDroppedTagBody(html, cursor, dropTag);
			cursor = skipped.next;
			if (skipped.closed) dropTag = null;
			continue;
		}

		const lt = html.indexOf("<", cursor);
		if (lt === -1) {
			appendText(stack, html.slice(cursor));
			break;
		}
		appendText(stack, html.slice(cursor, lt));

		const step = processTagAt(html, lt, stack);
		cursor = step.next;
		dropTag = step.dropTag;
	}
}

function clearChatEmptyState(): void {
	if (!S.chatMsgBox) return;
	const welcome = S.chatMsgBox.querySelector("#welcomeCard");
	if (welcome) welcome.remove();
	const noProviders = S.chatMsgBox.querySelector("#noProvidersCard");
	if (noProviders) noProviders.remove();
	S.chatMsgBox.classList.remove("chat-messages-empty");
}

// Scroll state for rAF-based auto-scroll — prevents re-entrancy during streaming
let isAutoScrolling = false;

// Scroll chat to bottom using requestAnimationFrame to sync with browser paint cycle.
// When force=false (default), checks isChatAtBottom() BEFORE scheduling to respect
// user scroll intent. Pass force=true for imperative scrolls (indicator click,
// autoScrollMode "always", user-sent messages).
export function scrollChatToBottom(force = false): void {
	if (!S.chatMsgBox) return;
	if (!force && (isAutoScrolling || !isChatAtBottom())) return;

	isAutoScrolling = true;

	requestAnimationFrame(() => {
		if (S.chatMsgBox) {
			S.chatMsgBox.scrollTop = S.chatMsgBox.scrollHeight;
			hideNewContentIndicator();
		}
		isAutoScrolling = false;
	});
}

/** Returns true when the chat scroll position is within `threshold` px of the bottom. */
export function isChatAtBottom(threshold = 60): boolean {
	if (!S.chatMsgBox) return true;
	const { scrollTop, scrollHeight, clientHeight } = S.chatMsgBox;
	return scrollHeight - scrollTop - clientHeight < threshold;
}

/**
 * Scroll to bottom only if the user is already near the bottom (smart auto-scroll).
 *
 * Dispatch pattern:
 * - autoScrollMode === "always" → force scroll (bypasses isChatAtBottom guard)
 * - isChatAtBottom() === true → user at bottom, scroll with new content
 * - else → show indicator, let user choose when to scroll
 */
export function smartScrollToBottom(): void {
	if (S.autoScrollMode === "always") {
		scrollChatToBottom(true);
		return;
	}
	if (isChatAtBottom()) {
		scrollChatToBottom();
	} else {
		showNewContentIndicator();
	}
}

/** Show the "new content" floating indicator on the chat area. */
export function showNewContentIndicator(): void {
	if (!S.chatMsgBox) return;
	let indicator = S.chatMsgBox.querySelector(".new-content-indicator") as HTMLButtonElement | null;
	if (!indicator) {
		indicator = document.createElement("button") as HTMLButtonElement;
		indicator.className = "new-content-indicator";
		indicator.type = "button";
		indicator.textContent = "↓ New messages";
		indicator.addEventListener("click", () => {
			scrollChatToBottom(true);
		});
		S.chatMsgBox.appendChild(indicator);
	}
}

/** Hide the "new content" floating indicator. */
export function hideNewContentIndicator(): void {
	if (!S.chatMsgBox) return;
	const indicator = S.chatMsgBox.querySelector(".new-content-indicator");
	if (indicator) indicator.remove();
}

export type MessageRole = "user" | "assistant" | "system" | "error";

export function chatAddMsg(cls: MessageRole, content: string, isHtml?: boolean): HTMLDivElement | null {
	if (!S.chatMsgBox) return null;
	clearChatEmptyState();
	const el = document.createElement("div");
	el.className = `msg ${cls}`;
	if (cls === "system") {
		el.classList.add("system-notice");
	} else if (cls === "error") {
		el.setAttribute("role", "alert");
	}
	if (isHtml) {
		appendSanitizedHtml(el, content);
	} else {
		el.textContent = content;
	}
	const category = cls === "assistant" ? "commentary" : cls === "system" ? "notices" : null;
	appendTimelineItem(el, category);
	if (!S.chatBatchLoading) {
		if (cls === "user") scrollChatToBottom(true);
		else smartScrollToBottom();
	}
	return el;
}

/**
 * Add a user message with image thumbnails below the text.
 */
export function chatAddMsgWithImages(
	cls: MessageRole,
	htmlContent: string,
	images: ImageAttachment[],
): HTMLDivElement | null {
	return chatAddMsgWithAttachments(cls, htmlContent, images, []);
}

function appendHtmlContent(el: HTMLElement, htmlContent: string): void {
	if (!htmlContent) return;
	const textDiv = document.createElement("div");
	appendSanitizedHtml(textDiv, htmlContent);
	el.appendChild(textDiv);
}

function appendImageAttachments(el: HTMLElement, images: ImageAttachment[]): void {
	if (images.length === 0) return;
	const thumbRow = document.createElement("div");
	thumbRow.className = "msg-image-row";
	for (const img of images) {
		const thumb = document.createElement("img");
		thumb.className = "msg-image-thumb";
		thumb.src = img.dataUrl;
		thumb.alt = img.name;
		thumbRow.appendChild(thumb);
	}
	el.appendChild(thumbRow);
}

function appendDocumentAttachments(el: HTMLElement, documents: DocumentAttachment[]): void {
	for (const doc of documents) {
		const mediaSrc =
			doc.url ||
			(doc.stored_filename
				? `/api/sessions/${encodeURIComponent(S.activeSessionKey)}/media/${encodeURIComponent(doc.stored_filename)}`
				: "#");
		renderDocument(el, mediaSrc, doc.display_name || doc.stored_filename, doc.mime_type, doc.size_bytes);
	}
}

export function chatAddMsgWithAttachments(
	cls: MessageRole,
	htmlContent: string,
	images: ImageAttachment[],
	documents: DocumentAttachment[],
): HTMLDivElement | null {
	if (!S.chatMsgBox) return null;
	clearChatEmptyState();
	const el = document.createElement("div");
	el.className = `msg ${cls}`;
	appendHtmlContent(el, htmlContent);
	appendImageAttachments(el, images);
	appendDocumentAttachments(el, documents);
	const category = cls === "assistant" ? "commentary" : cls === "system" ? "notices" : null;
	appendTimelineItem(el, category);
	if (!S.chatBatchLoading) {
		if (cls === "user") scrollChatToBottom(true);
		else smartScrollToBottom();
	}
	return el;
}

export function stripChannelPrefix(text: string): string {
	return text.replace(/^\[Telegram(?:\s+from\s+[^\]]+)?\]\s*/, "");
}

export interface ChannelFooterInfo {
	channel_type?: string;
	username?: string;
	sender_name?: string;
	message_kind?: string;
}

export function appendChannelFooter(el: HTMLElement, channel: ChannelFooterInfo): void {
	const ft = document.createElement("div");
	ft.className = "msg-channel-footer";
	let label = channel.channel_type || "channel";
	const who = channel.username ? `@${channel.username}` : channel.sender_name;
	if (who) label += ` \u00b7 ${who}`;
	if (channel.message_kind === "voice") {
		const icon = document.createElement("span");
		icon.className = "voice-icon";
		icon.setAttribute("aria-hidden", "true");
		ft.appendChild(icon);
	}

	const text = document.createElement("span");
	text.textContent = `via ${label}`;
	ft.appendChild(text);
	el.appendChild(ft);
}

export function removeThinking(): void {
	const el = document.getElementById("thinkingIndicator");
	if (el) el.remove();
}

export function appendReasoningDisclosure(
	messageEl: HTMLElement | null,
	reasoningText: string | null | undefined,
): HTMLDetailsElement | null {
	if (!messageEl) return null;
	const normalized = String(reasoningText || "").trim();
	if (!normalized) return null;
	const existing = messageEl.querySelector(".msg-reasoning");
	if (existing) existing.remove();
	const details = document.createElement("details");
	details.className = "msg-reasoning";
	const summary = document.createElement("summary");
	summary.className = "msg-reasoning-summary";
	summary.textContent = "Reasoning";
	details.appendChild(summary);
	const body = document.createElement("div");
	body.className = "msg-reasoning-body";
	body.textContent = normalized;
	details.appendChild(body);
	messageEl.appendChild(details);
	decorateReasoningDisclosure(details);
	return details;
}

export function chatAddErrorCard(err: ErrorCardData): void {
	if (!S.chatMsgBox) return;
	clearChatEmptyState();
	const el = document.createElement("div");
	el.className = "msg error-card";

	const icon = document.createElement("div");
	icon.className = "error-icon";
	icon.textContent = err.icon || "\u26A0\uFE0F";
	el.appendChild(icon);

	const body = document.createElement("div");
	body.className = "error-body";

	const title = document.createElement("div");
	title.className = "error-title";
	title.textContent = err.title;
	body.appendChild(title);

	if (err.detail) {
		const detail = document.createElement("div");
		detail.className = "error-detail";
		detail.textContent = err.detail;
		body.appendChild(detail);
	}

	if (err.provider) {
		const prov = document.createElement("div");
		prov.className = "error-detail";
		prov.textContent = `Provider: ${err.provider}`;
		prov.style.marginTop = "4px";
		prov.style.opacity = "0.6";
		body.appendChild(prov);
	}

	if (err.resetsAt) {
		const countdown = document.createElement("div");
		countdown.className = "error-countdown";
		el.appendChild(body);
		el.appendChild(countdown);
		updateCountdown(countdown, err.resetsAt);
		const timer = setInterval(() => {
			if (updateCountdown(countdown, err.resetsAt!)) clearInterval(timer);
		}, 1000);
	} else {
		el.appendChild(body);
	}

	appendChatElement(el);
	smartScrollToBottom();
}

export function chatAddErrorMsg(message: string): void {
	chatAddErrorCard(parseErrorMessage(message));
}

export function renderApprovalCard(requestId: string, command: string): void {
	if (!S.chatMsgBox) return;
	clearChatEmptyState();
	const tpl = S.$<HTMLTemplateElement>("tpl-approval-card")!;
	const frag = tpl.content.cloneNode(true) as DocumentFragment;
	const card = frag.firstElementChild as HTMLElement;
	card.id = `approval-${requestId}`;

	(card.querySelector(".approval-cmd") as HTMLElement).textContent = command;

	const allowBtn = card.querySelector(".approval-allow") as HTMLButtonElement;
	const denyBtn = card.querySelector(".approval-deny") as HTMLButtonElement;
	allowBtn.onclick = () => {
		resolveApproval(requestId, "approved", command, card);
	};
	denyBtn.onclick = () => {
		resolveApproval(requestId, "denied", null, card);
	};

	const countdown = card.querySelector(".approval-countdown") as HTMLElement;
	let remaining = 120;
	const timer = setInterval(() => {
		remaining--;
		countdown.textContent = `${remaining}s`;
		if (remaining <= 0) {
			clearInterval(timer);
			card.classList.add("approval-expired");
			allowBtn.disabled = true;
			denyBtn.disabled = true;
			countdown.textContent = "expired";
		}
	}, 1000);
	countdown.textContent = `${remaining}s`;

	appendChatElement(card);
	smartScrollToBottom();
}

export function resolveApproval(requestId: string, decision: string, command: string | null, card: HTMLElement): void {
	const params: Record<string, string> = { requestId, decision };
	if (command) params.command = command;
	sendRpc("exec.approval.resolve", params).then(() => {
		card.classList.add("approval-resolved");
		card.querySelectorAll<HTMLButtonElement>(".approval-btn").forEach((b) => {
			b.disabled = true;
		});
		const status = document.createElement("div");
		status.className = "approval-status";
		status.textContent = decision === "approved" ? "Allowed" : "Denied";
		card.appendChild(status);
	});
}

export function highlightAndScroll(msgEls: (HTMLElement | null)[], messageIndex: number, query: string): void {
	let target: HTMLElement | null = null;
	if (messageIndex >= 0 && messageIndex < msgEls.length && msgEls[messageIndex]) {
		target = msgEls[messageIndex];
	}
	const lowerQ = query.toLowerCase();
	if (!target || (target.textContent || "").toLowerCase().indexOf(lowerQ) === -1) {
		for (const candidate of msgEls) {
			if (candidate && (candidate.textContent || "").toLowerCase().indexOf(lowerQ) !== -1) {
				target = candidate;
				break;
			}
		}
	}
	if (!target) return;
	expandTimelineItem(target);
	msgEls.forEach((el) => {
		if (el) highlightTermInElement(el, query);
	});
	// Reveal any collapsed disclosure containing the matched text.
	for (const mark of target.querySelectorAll("mark.search-term-highlight")) {
		let details = mark.closest("details");
		while (details) {
			details.open = true;
			details = details.parentElement?.closest("details") ?? null;
		}
	}
	target.scrollIntoView({ behavior: "smooth", block: "center" });
	target.classList.add("search-highlight-msg");
	setTimeout(() => {
		if (!S.chatMsgBox) return;
		S.chatMsgBox.querySelectorAll("mark.search-term-highlight").forEach((m) => {
			const parent = m.parentNode!;
			parent.replaceChild(document.createTextNode(m.textContent || ""), m);
			parent.normalize();
		});
		S.chatMsgBox.querySelectorAll(".search-highlight-msg").forEach((el) => {
			el.classList.remove("search-highlight-msg");
		});
	}, 5000);
}

export function highlightTermInElement(el: HTMLElement, query: string): void {
	const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, null);
	const nodes: Text[] = [];
	while (walker.nextNode()) nodes.push(walker.currentNode as Text);
	const lowerQ = query.toLowerCase();
	nodes.forEach((textNode) => {
		const text = textNode.nodeValue || "";
		const lowerText = text.toLowerCase();
		let idx = lowerText.indexOf(lowerQ);
		if (idx === -1) return;
		const frag = document.createDocumentFragment();
		let pos = 0;
		while (idx !== -1) {
			if (idx > pos) frag.appendChild(document.createTextNode(text.substring(pos, idx)));
			const mark = document.createElement("mark");
			mark.className = "search-term-highlight";
			mark.textContent = text.substring(idx, idx + query.length);
			frag.appendChild(mark);
			pos = idx + query.length;
			idx = lowerText.indexOf(lowerQ, pos);
		}
		if (pos < text.length) frag.appendChild(document.createTextNode(text.substring(pos)));
		textNode.parentNode?.replaceChild(frag, textNode);
	});
}

export function chatAutoResize(): void {
	if (!S.chatInput) return;
	S.chatInput.style.height = "auto";
	S.chatInput.style.height = `${Math.min(S.chatInput.scrollHeight, 120)}px`;
}

export function updateCommandInputUI(): void {
	if (!S.chatInput) return;
	const row = S.chatInput.closest(".chat-input-row");
	if (row) {
		row.classList.toggle("command-mode", S.commandModeEnabled);
	}
	const prompt = S.$("chatCommandPrompt");
	if (prompt) {
		prompt.textContent = S.sessionExecPromptSymbol || "$";
		prompt.classList.toggle("chat-command-prompt-hidden", !S.commandModeEnabled);
		prompt.setAttribute("aria-hidden", S.commandModeEnabled ? "false" : "true");
	}
	if (S.commandModeEnabled) {
		(S.chatInput as HTMLTextAreaElement).placeholder = "Run shell command\u2026";
		S.chatInput.setAttribute("aria-label", "Command input");
	} else {
		const activeSession = sessionStore.activeSession.value;
		(S.chatInput as HTMLTextAreaElement).placeholder = defaultChatInputPlaceholder(
			activeSession ? activeSession.toMeta() : null,
		);
		S.chatInput.setAttribute("aria-label", "Chat input");
	}
	updateTokenBar();
}

export function setComposerStopButton(active: boolean, sessionKey: string = S.activeSessionKey): void {
	const btn = S.$<HTMLButtonElement>("sendBtn");
	if (!btn) return;
	const icon = btn.querySelector(".icon");
	btn.classList.toggle("is-stop", active);
	btn.classList.remove("is-stopping");
	btn.dataset.mode = active ? "stop" : "send";
	btn.dataset.stopSessionKey = active ? sessionKey : "";
	btn.title = active ? "Stop generation" : "Send";
	btn.setAttribute("aria-label", active ? "Stop generation" : "Send");
	btn.disabled = active ? false : !S.connected;
	if (icon) {
		icon.classList.toggle("icon-arrow-up", !active);
		icon.classList.toggle("icon-stop", active);
	}
}

export function updateTokenBar(): void {
	const bar = S.$("tokenBar");
	if (!bar) return;
	const total =
		S.sessionCurrentContextTokens || S.sessionCurrentInputTokens || S.sessionTokens.input + S.sessionTokens.output;
	let text = formatTokens(total);
	if (S.sessionContextWindow > 0) {
		const pct = Math.min(100, Math.max(0, Math.round((total / S.sessionContextWindow) * 100)));
		text += ` (${pct}%)`;
	}
	bar.title = total > 0 ? "Context tokens used by the latest assistant turn" : "";
	if (text === "0 (0%)") {
		text = "";
	}
	if (!S.sessionToolsEnabled) {
		text += `${text ? " \u00b7 " : ""}Tools: disabled`;
	}
	if (S.commandModeEnabled) {
		text += `${text ? " \u00b7 " : ""}/sh mode`;
	}
	bar.textContent = text;
}
