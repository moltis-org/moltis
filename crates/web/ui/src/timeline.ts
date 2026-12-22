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
const COLLAPSED_LABEL_ATTR = "data-timeline-collapsed-label";
const GROUP_CLASS = "timeline-group";
const GROUP_BODY_CLASS = "timeline-group-body";
const GROUP_SUMMARY_CLASS = "timeline-group-summary";
const FLOATING_CLASSES: Record<string, true> = {
	"new-content-indicator": true,
	"session-load-indicator": true,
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
		el.setAttribute(COLLAPSED_LABEL_ATTR, collapsedLabelFor(category));
	} else {
		el.removeAttribute(COLLAPSED_LABEL_ATTR);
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

function lastContentChild(container: HTMLElement): HTMLElement | null {
	let el = container.lastElementChild as HTMLElement | null;
	while (el && FLOATING_CLASSES[el.classList[0] || ""]) {
		el = el.previousElementSibling as HTMLElement | null;
	}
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
	const indicator = Array.from(container.children).find((child) => child.classList.contains("new-content-indicator"));
	container.insertBefore(group, indicator || null);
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
		box.appendChild(el);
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
		box.appendChild(el);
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
		el.removeAttribute(COLLAPSED_LABEL_ATTR);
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

function handleTimelineClick(event: MouseEvent): void {
	const target = event.target instanceof Element ? event.target : null;
	if (!target) return;
	const card = target.closest<HTMLElement>(`.exec-card.${COLLAPSIBLE_CLASS}`);
	if (card) {
		if (card.classList.contains(COLLAPSED_CLASS)) {
			card.classList.remove(COLLAPSED_CLASS);
			return;
		}
		if (target.closest(".exec-prompt")) {
			card.classList.add(COLLAPSED_CLASS);
		}
		return;
	}
	const collapsedMsg = target.closest<HTMLElement>(`.msg.${COLLAPSIBLE_CLASS}.${COLLAPSED_CLASS}`);
	if (collapsedMsg) {
		collapsedMsg.classList.remove(COLLAPSED_CLASS);
	}
}

export function initTimeline(): void {
	teardownTimeline();
	const box = S.chatMsgBox;
	if (!box) return;
	boundBox = box;
	clickHandler = handleTimelineClick;
	box.addEventListener("click", clickHandler);
	applyTimelineSettingsToChat();
}

export function teardownTimeline(): void {
	if (boundBox && clickHandler) {
		boundBox.removeEventListener("click", clickHandler);
	}
	boundBox = null;
	clickHandler = null;
}
