// ── Session timeline layout ───────────────────────────────────
//
// Applies the user's timeline preferences (grouping, default collapse
// state, category visibility) to the chat transcript DOM. Items carry
// `data-timeline-category`; consecutive top-level items of a groupable
// category are wrapped in a `.timeline-group` <details> element.

import * as S from "./state";
import {
	TIMELINE_CATEGORY_LABELS,
	type TimelineCategoryId,
	type TimelineCategorySettings,
	timelineCategorySupportsGroup,
	timelineSettings,
} from "./timeline-settings";

const CATEGORY_ATTR = "data-timeline-category";
const HIDDEN_CLASS = "timeline-category-hidden";
const COLLAPSIBLE_CLASS = "timeline-collapsible";
const COLLAPSED_CLASS = "timeline-item-collapsed";
const TOGGLE_CLASS = "timeline-item-toggle";
const GROUP_CLASS = "timeline-group";
const GROUP_BODY_CLASS = "timeline-group-body";
const GROUP_SUMMARY_CLASS = "timeline-group-summary";
const FLOATING_CLASSES: Record<string, true> = {
	"new-content-indicator": true,
};

const SHELL_TOOLS: Record<string, true> = { exec: true };
const EDIT_TOOLS: Record<string, true> = {
	edit: true,
	write: true,
	multiedit: true,
	apply_patch: true,
	patch: true,
	notebookedit: true,
};
const SUBAGENT_TOOLS: Record<string, true> = {
	spawn_agent: true,
	spawn_status: true,
	spawn_result: true,
	spawn_list: true,
	cancel_spawn: true,
};

/** Map a backend tool name to its timeline category. */
export function classifyToolCategory(toolName: string | null | undefined): TimelineCategoryId {
	const name = String(toolName || "")
		.trim()
		.toLowerCase();
	if (SHELL_TOOLS[name]) return "shell";
	if (EDIT_TOOLS[name]) return "edits";
	if (SUBAGENT_TOOLS[name]) return "subagents";
	return "other-tools";
}

function markCategory(el: HTMLElement, category: TimelineCategoryId): void {
	el.setAttribute(CATEGORY_ATTR, category);
}

export function timelineGroupSummaryText(category: TimelineCategoryId, count: number): string {
	return `${TIMELINE_CATEGORY_LABELS[category]} (${count})`;
}

function collapsedLabelFor(category: TimelineCategoryId): string {
	switch (category) {
		case "notices":
			return "Show notice";
		case "commentary":
			return "Show message";
		case "shell":
			return "Show command";
		default:
			return "Show tool call";
	}
}

function syncToggleState(el: HTMLElement, expanded: boolean): void {
	const prompt = el.querySelector<HTMLElement>(":scope > .exec-prompt");
	prompt?.setAttribute("aria-expanded", expanded ? "true" : "false");
	const toggle = el.querySelector<HTMLElement>(`:scope > .${TOGGLE_CLASS}`);
	toggle?.setAttribute("aria-expanded", expanded ? "true" : "false");
}

function ensureItemToggle(el: HTMLElement, label: string): void {
	const expanded = !el.classList.contains(COLLAPSED_CLASS);
	if (el.classList.contains("exec-card")) {
		const prompt = el.querySelector<HTMLElement>(":scope > .exec-prompt");
		if (!prompt) return;
		prompt.setAttribute("role", "button");
		prompt.setAttribute("tabindex", "0");
		syncToggleState(el, expanded);
		return;
	}
	let toggle = el.querySelector<HTMLButtonElement>(`:scope > .${TOGGLE_CLASS}`);
	if (!toggle) {
		toggle = document.createElement("button");
		toggle.type = "button";
		toggle.className = TOGGLE_CLASS;
		el.insertBefore(toggle, el.firstChild);
	} else if (toggle !== el.firstElementChild) {
		el.insertBefore(toggle, el.firstChild);
	}
	toggle.textContent = label;
	syncToggleState(el, expanded);
}

/** Re-attach the collapse toggle after an item's markup has been replaced (e.g. streamed replies). */
export function refreshTimelineItemToggle(el: HTMLElement): void {
	if (!el.classList.contains(COLLAPSIBLE_CLASS)) return;
	const category = el.getAttribute(CATEGORY_ATTR) as TimelineCategoryId | null;
	if (!category || category === "thinking") return;
	ensureItemToggle(el, collapsedLabelFor(category));
}

/** Plain text for copying a message, excluding timeline-only controls. */
export function copyableMessageText(el: Element): string {
	const clone = el.cloneNode(true) as Element;
	clone.querySelectorAll(`.${TOGGLE_CLASS}`).forEach((toggle) => {
		toggle.remove();
	});
	return (clone.textContent || "").trim();
}

function cleanupItemToggle(el: HTMLElement): void {
	el.querySelectorAll(`:scope > .${TOGGLE_CLASS}`).forEach((toggle) => {
		toggle.remove();
	});
	const prompt = el.querySelector<HTMLElement>(":scope > .exec-prompt");
	if (prompt) {
		prompt.removeAttribute("role");
		prompt.removeAttribute("tabindex");
		prompt.removeAttribute("aria-expanded");
	}
}

function applyCategoryCollapse(
	el: HTMLElement,
	category: TimelineCategoryId,
	cfg: TimelineCategorySettings,
	grouped: boolean,
): void {
	if (category === "thinking") {
		if (el instanceof HTMLDetailsElement) el.open = !cfg.collapse;
		el.classList.toggle(HIDDEN_CLASS, !cfg.visible);
		return;
	}
	// Only make items individually collapsible when Collapse is enabled and
	// they are not already governed by a group wrapper.
	const collapsible = !grouped && cfg.collapse;
	el.classList.toggle(COLLAPSIBLE_CLASS, collapsible);
	el.classList.toggle(COLLAPSED_CLASS, collapsible);
	if (collapsible) {
		ensureItemToggle(el, collapsedLabelFor(category));
	} else {
		cleanupItemToggle(el);
	}
	if (!grouped) el.classList.toggle(HIDDEN_CLASS, !cfg.visible);
}

/** Style a reasoning disclosure (nested inside a card or message). */
export function decorateReasoningDisclosure(details: HTMLDetailsElement): void {
	details.setAttribute(CATEGORY_ATTR, "thinking");
	const cfg = timelineSettings.value.categories.thinking;
	details.open = !cfg.collapse;
	details.classList.toggle(HIDDEN_CLASS, !cfg.visible);
}

function trailingFloatingAnchor(container: HTMLElement): HTMLElement | null {
	let anchor: HTMLElement | null = null;
	let el = container.lastElementChild as HTMLElement | null;
	while (el && FLOATING_CLASSES[el.classList[0] || ""]) {
		anchor = el;
		el = el.previousElementSibling as HTMLElement | null;
	}
	return anchor;
}

function lastContentChild(container: HTMLElement): HTMLElement | null {
	const anchor = trailingFloatingAnchor(container);
	if (anchor) return anchor.previousElementSibling as HTMLElement | null;
	return container.lastElementChild as HTMLElement | null;
}

/** Append a transcript item before floating UI (e.g. the new-messages button). */
export function appendChatElement(el: HTMLElement): HTMLElement {
	const box = S.chatMsgBox;
	if (!box) return el;
	const anchor = trailingFloatingAnchor(box);
	if (anchor) box.insertBefore(el, anchor);
	else box.appendChild(el);
	return el;
}

function findTrailingGroup(container: HTMLElement, category: TimelineCategoryId): HTMLDetailsElement | null {
	const last = lastContentChild(container);
	if (
		last instanceof HTMLDetailsElement &&
		last.classList.contains(GROUP_CLASS) &&
		last.getAttribute(CATEGORY_ATTR) === category
	) {
		return last;
	}
	return null;
}

function groupBody(group: HTMLElement): HTMLElement | null {
	return group.querySelector<HTMLElement>(`:scope > .${GROUP_BODY_CLASS}`);
}

function updateGroupSummary(group: HTMLElement): void {
	const category = group.getAttribute(CATEGORY_ATTR) as TimelineCategoryId | null;
	const body = groupBody(group);
	const summary = group.querySelector<HTMLElement>(`:scope > .${GROUP_SUMMARY_CLASS}`);
	if (!(category && summary)) return;
	summary.textContent = timelineGroupSummaryText(category, body ? body.children.length : 0);
}

function createGroupElement(category: TimelineCategoryId, cfg: TimelineCategorySettings): HTMLDetailsElement {
	const group = document.createElement("details");
	group.className = GROUP_CLASS;
	group.setAttribute(CATEGORY_ATTR, category);
	group.open = !cfg.collapse;
	group.classList.toggle(HIDDEN_CLASS, !cfg.visible);
	const summary = document.createElement("summary");
	summary.className = GROUP_SUMMARY_CLASS;
	summary.textContent = timelineGroupSummaryText(category, 0);
	const body = document.createElement("div");
	body.className = GROUP_BODY_CLASS;
	group.appendChild(summary);
	group.appendChild(body);
	return group;
}

function ensureTimelineGroup(
	container: HTMLElement,
	category: TimelineCategoryId,
	cfg: TimelineCategorySettings,
): HTMLDetailsElement {
	const existing = findTrailingGroup(container, category);
	if (existing) return existing;
	const group = createGroupElement(category, cfg);
	const anchor = trailingFloatingAnchor(container);
	if (anchor) container.insertBefore(group, anchor);
	else container.appendChild(group);
	return group;
}

/**
 * Append an item to the chat transcript, applying the timeline preferences.
 * `category` of null appends the element untouched (user messages, cards, etc).
 */
export function appendTimelineItem(el: HTMLElement, category: TimelineCategoryId | null = null): HTMLElement {
	const box = S.chatMsgBox;
	if (!box) return el;
	if (!category) {
		appendChatElement(el);
		return el;
	}
	markCategory(el, category);
	const cfg = timelineSettings.value.categories[category];
	if (cfg.group && timelineCategorySupportsGroup(category)) {
		const group = ensureTimelineGroup(box, category, cfg);
		applyCategoryCollapse(el, category, cfg, true);
		groupBody(group)?.appendChild(el);
		updateGroupSummary(group);
	} else {
		applyCategoryCollapse(el, category, cfg, false);
		appendChatElement(el);
	}
	return el;
}

function unwrapTimelineGroups(container: HTMLElement): void {
	const groups = container.querySelectorAll<HTMLElement>(`:scope > .${GROUP_CLASS}`);
	groups.forEach((group) => {
		const body = groupBody(group);
		if (body) {
			for (const item of Array.from(body.children)) {
				group.parentNode?.insertBefore(item, group);
			}
		}
		group.remove();
	});
}

function resetTimelineDecorations(container: HTMLElement): void {
	container.querySelectorAll<HTMLElement>(`[${CATEGORY_ATTR}]`).forEach((el) => {
		el.classList.remove(COLLAPSIBLE_CLASS, COLLAPSED_CLASS, HIDDEN_CLASS);
		cleanupItemToggle(el);
	});
}

function itemsInGroupRun(children: HTMLElement[], start: number, category: TimelineCategoryId): number {
	let next = start + 1;
	while (next < children.length) {
		const candidate = children[next];
		if (candidate.getAttribute(CATEGORY_ATTR) !== category || !candidate.parentElement) break;
		next++;
	}
	return next;
}

function wrapGroupRun(
	container: HTMLElement,
	category: TimelineCategoryId,
	cfg: TimelineCategorySettings,
	run: HTMLElement[],
): void {
	const group = createGroupElement(category, cfg);
	container.insertBefore(group, run[0]);
	const body = groupBody(group);
	for (const item of run) {
		applyCategoryCollapse(item, category, cfg, true);
		body?.appendChild(item);
	}
	updateGroupSummary(group);
}

/**
 * Rebuild the timeline layout from the current settings. Used when the chat
 * page is initialized; incremental appends use appendTimelineItem().
 */
export function applyTimelineSettingsToChat(): void {
	const box = S.chatMsgBox;
	if (!box) return;
	unwrapTimelineGroups(box);
	resetTimelineDecorations(box);

	const categories = timelineSettings.value.categories;
	const children = Array.from(box.children) as HTMLElement[];
	let index = 0;
	while (index < children.length) {
		const el = children[index];
		const category = el.getAttribute(CATEGORY_ATTR) as TimelineCategoryId | null;
		const cfg = category && el.parentElement === box ? categories[category] : undefined;
		if (!(cfg && category)) {
			index++;
			continue;
		}
		if (cfg.group && timelineCategorySupportsGroup(category)) {
			const end = itemsInGroupRun(children, index, category);
			wrapGroupRun(box, category, cfg, children.slice(index, end));
			index = end;
		} else {
			applyCategoryCollapse(el, category, cfg, false);
			index++;
		}
	}

	// Reasoning disclosures are nested inside messages/cards; update them separately.
	box.querySelectorAll<HTMLDetailsElement>(".msg-reasoning").forEach((details) => {
		decorateReasoningDisclosure(details);
	});
}

/** Reveal a collapsed item and open any enclosing timeline group. */
export function expandTimelineItem(el: HTMLElement): void {
	if (el.classList.contains(COLLAPSED_CLASS)) {
		el.classList.remove(COLLAPSED_CLASS);
		syncToggleState(el, true);
	}
	const group = el.closest<HTMLDetailsElement>(`.${GROUP_CLASS}`);
	if (group) group.open = true;
	if (el instanceof HTMLDetailsElement && el.classList.contains(GROUP_CLASS)) {
		el.open = true;
	}
}

/** Last rendered chat item, unwrapping an enclosing timeline group if present. */
export function lastChatItemElement(): HTMLElement | null {
	const box = S.chatMsgBox;
	if (!box) return null;
	const last = lastContentChild(box);
	if (!last) return null;
	if (last.classList.contains(GROUP_CLASS)) {
		const body = groupBody(last);
		const items = body?.children;
		if (items && items.length > 0) return items[items.length - 1] as HTMLElement;
		return null;
	}
	return last;
}

/** Remove an item, dropping its group wrapper when the group becomes empty. */
export function removeTimelineItem(el: HTMLElement): void {
	const parent = el.parentElement;
	el.remove();
	if (!parent?.classList.contains(GROUP_BODY_CLASS)) return;
	if (parent.children.length === 0) {
		parent.parentElement?.remove();
		return;
	}
	const group = parent.parentElement;
	if (group) updateGroupSummary(group);
}

/** Remove the last rendered chat item (group-aware). */
export function removeLastChatItem(): void {
	const box = S.chatMsgBox;
	if (!box) return;
	const last = lastContentChild(box);
	if (!last) return;
	if (last.classList.contains(GROUP_CLASS)) {
		const body = groupBody(last);
		const item = body?.lastElementChild as HTMLElement | null;
		if (!item) {
			last.remove();
			return;
		}
		removeTimelineItem(item);
		return;
	}
	last.remove();
}

// ── Interaction handling ─────────────────────────────────────

let boundBox: HTMLElement | null = null;
let clickHandler: ((event: MouseEvent) => void) | null = null;
let keydownHandler: ((event: KeyboardEvent) => void) | null = null;

function handleTimelineClick(event: MouseEvent): void {
	const target = event.target instanceof Element ? event.target : null;
	if (!target) return;
	const card = target.closest<HTMLElement>(`.exec-card.${COLLAPSIBLE_CLASS}`);
	if (card) {
		if (card.classList.contains(COLLAPSED_CLASS)) {
			card.classList.remove(COLLAPSED_CLASS);
			syncToggleState(card, true);
			return;
		}
		if (target.closest(".exec-prompt")) {
			card.classList.add(COLLAPSED_CLASS);
			syncToggleState(card, false);
		}
		return;
	}
	const collapsedMsg = target.closest<HTMLElement>(`.msg.${COLLAPSIBLE_CLASS}.${COLLAPSED_CLASS}`);
	if (collapsedMsg) {
		collapsedMsg.classList.remove(COLLAPSED_CLASS);
		syncToggleState(collapsedMsg, true);
	}
}

function handleTimelineKeydown(event: KeyboardEvent): void {
	if (event.key !== "Enter" && event.key !== " ") return;
	const target = event.target instanceof Element ? event.target : null;
	if (!target) return;
	const prompt = target.closest<HTMLElement>(".exec-prompt");
	if (!prompt) return;
	const card = prompt.closest<HTMLElement>(`.exec-card.${COLLAPSIBLE_CLASS}`);
	if (!card) return;
	event.preventDefault();
	const collapse = !card.classList.contains(COLLAPSED_CLASS);
	card.classList.toggle(COLLAPSED_CLASS, collapse);
	syncToggleState(card, !collapse);
}

export function initTimeline(): void {
	teardownTimeline();
	const box = S.chatMsgBox;
	if (!box) return;
	boundBox = box;
	clickHandler = handleTimelineClick;
	keydownHandler = handleTimelineKeydown;
	box.addEventListener("click", clickHandler);
	box.addEventListener("keydown", keydownHandler);
	applyTimelineSettingsToChat();
}

export function teardownTimeline(): void {
	if (boundBox && clickHandler) {
		boundBox.removeEventListener("click", clickHandler);
	}
	if (boundBox && keydownHandler) {
		boundBox.removeEventListener("keydown", keydownHandler);
	}
	boundBox = null;
	clickHandler = null;
	keydownHandler = null;
}
