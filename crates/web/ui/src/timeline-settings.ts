// ── Session timeline display settings ─────────────────────────
//
// UI-only preferences (persisted in localStorage) controlling how
// chat activity is grouped, collapsed, and filtered in the session
// timeline. Grouping wraps consecutive top-level items of the same
// category; collapsing controls each item's default state.

import { signal } from "@preact/signals";

export const TIMELINE_CATEGORY_IDS = [
	"shell",
	"edits",
	"thinking",
	"subagents",
	"notices",
	"other-tools",
	"commentary",
] as const;

export type TimelineCategoryId = (typeof TIMELINE_CATEGORY_IDS)[number];

export interface TimelineCategorySettings {
	visible: boolean;
	group: boolean;
	collapse: boolean;
}

export interface TimelineSettings {
	detail: number;
	custom: boolean;
	categories: Record<TimelineCategoryId, TimelineCategorySettings>;
}

export const TIMELINE_CATEGORY_LABELS: Record<TimelineCategoryId, string> = {
	shell: "Shell",
	edits: "Edits",
	thinking: "Thinking",
	subagents: "Subagents",
	notices: "Notices",
	"other-tools": "Other tools",
	commentary: "Commentary",
};

export const TIMELINE_DETAIL_LABELS = ["Minimal", "Compact", "Balanced", "Detailed", "Full detail"] as const;
export const TIMELINE_DETAIL_MIN = 0;
export const TIMELINE_DETAIL_MAX = TIMELINE_DETAIL_LABELS.length - 1;

const STORAGE_KEY = "moltis-timeline";

type CategoryOverride = Partial<TimelineCategorySettings>;
type PresetMap = Partial<Record<TimelineCategoryId, CategoryOverride>>;

/**
 * Categories whose items are direct children of the chat transcript and can
 * therefore be wrapped into group containers. Thinking disclosures are nested
 * inside their parent message/card and only support visibility + collapse.
 */
export function timelineCategorySupportsGroup(id: TimelineCategoryId): boolean {
	return id !== "thinking";
}

function buildCategories(preset: PresetMap = {}): Record<TimelineCategoryId, TimelineCategorySettings> {
	const categories = {} as Record<TimelineCategoryId, TimelineCategorySettings>;
	for (const id of TIMELINE_CATEGORY_IDS) {
		categories[id] = { visible: true, group: false, collapse: false, ...(preset[id] || {}) };
	}
	return categories;
}

/**
 * Detail presets from most compact (0) to full detail (4). Presets never hide
 * content; they only turn grouping/collapsing on or off. Reasoning disclosures
 * stay collapsed by default in every preset (matching the historical default),
 * but can be expanded via the advanced toggle.
 */
const TIMELINE_PRESETS: Record<number, PresetMap> = {
	0: {
		shell: { group: true, collapse: true },
		edits: { group: true, collapse: true },
		thinking: { collapse: true },
		subagents: { collapse: true },
		notices: { collapse: true },
		"other-tools": { group: true, collapse: true },
		commentary: { collapse: true },
	},
	1: {
		shell: { group: true, collapse: true },
		edits: { group: true, collapse: true },
		thinking: { collapse: true },
		subagents: { collapse: true },
		notices: { collapse: true },
		"other-tools": { group: true, collapse: true },
	},
	2: {
		shell: { group: true, collapse: true },
		edits: { group: true, collapse: true },
		thinking: { collapse: true },
		subagents: { collapse: true },
		"other-tools": { group: true, collapse: true },
	},
	3: {
		shell: { group: true },
		edits: { group: true },
		thinking: { collapse: true },
		"other-tools": { group: true },
	},
	4: {
		thinking: { collapse: true },
	},
};

function defaultTimelineSettings(): TimelineSettings {
	return {
		detail: TIMELINE_DETAIL_MAX,
		custom: false,
		categories: buildCategories(TIMELINE_PRESETS[TIMELINE_DETAIL_MAX]),
	};
}

function sanitizeCategory(raw: unknown, fallback: TimelineCategorySettings): TimelineCategorySettings {
	if (!raw || typeof raw !== "object") return fallback;
	const record = raw as Record<string, unknown>;
	return {
		visible: typeof record.visible === "boolean" ? record.visible : fallback.visible,
		group: typeof record.group === "boolean" ? record.group : fallback.group,
		collapse: typeof record.collapse === "boolean" ? record.collapse : fallback.collapse,
	};
}

function loadTimelineSettings(): TimelineSettings {
	const fallback = defaultTimelineSettings();
	try {
		const stored = localStorage.getItem(STORAGE_KEY);
		if (!stored) return fallback;
		const parsed = JSON.parse(stored) as Partial<TimelineSettings> | null;
		if (!parsed || typeof parsed !== "object") return fallback;
		const detail =
			typeof parsed.detail === "number" &&
			Number.isInteger(parsed.detail) &&
			parsed.detail >= TIMELINE_DETAIL_MIN &&
			parsed.detail <= TIMELINE_DETAIL_MAX
				? parsed.detail
				: fallback.detail;
		const custom = typeof parsed.custom === "boolean" ? parsed.custom : false;
		const presetCategories = buildCategories(TIMELINE_PRESETS[detail]);
		const storedCategories =
			parsed.categories && typeof parsed.categories === "object"
				? (parsed.categories as Record<string, unknown>)
				: null;
		const categories = {} as Record<TimelineCategoryId, TimelineCategorySettings>;
		for (const id of TIMELINE_CATEGORY_IDS) {
			categories[id] = sanitizeCategory(storedCategories?.[id], presetCategories[id]);
		}
		return { detail, custom, categories };
	} catch {
		return fallback;
	}
}

function persist(next: TimelineSettings): void {
	timelineSettings.value = next;
	try {
		localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
	} catch {
		// Storage may be unavailable (private browsing / quota); keep in-memory settings.
	}
}

export const timelineSettings = signal<TimelineSettings>(loadTimelineSettings());

/** Select a preset position on the "Timeline detail" slider. */
export function setTimelineDetail(detail: number): void {
	const clamped = Math.min(TIMELINE_DETAIL_MAX, Math.max(TIMELINE_DETAIL_MIN, Math.round(detail)));
	persist({
		detail: clamped,
		custom: false,
		categories: buildCategories(TIMELINE_PRESETS[clamped]),
	});
}

/** Update one category toggle. Any manual change marks the settings as custom. */
export function setTimelineCategorySetting(id: TimelineCategoryId, patch: Partial<TimelineCategorySettings>): void {
	const current = timelineSettings.value;
	const existing = current.categories[id];
	if (!existing) return;
	const nextCategory: Partial<TimelineCategorySettings> = { ...patch };
	if (!timelineCategorySupportsGroup(id)) delete nextCategory.group;
	persist({
		detail: current.detail,
		custom: true,
		categories: {
			...current.categories,
			[id]: { ...existing, ...nextCategory },
		},
	});
}

/** Restore defaults (Full detail preset, all categories visible). */
export function resetTimelineSettings(): void {
	persist(defaultTimelineSettings());
}
