// ── Timeline section ──────────────────────────────────────────
//
// Appearance controls for the chat transcript: a "Timeline detail" preset
// slider plus per-category visibility / grouping / collapse toggles.
// Preferences are stored in localStorage via timeline-settings.ts.

import type { VNode } from "preact";
import { SectionHeading } from "../../components/forms";
import {
	setTimelineCategorySetting,
	setTimelineDetail,
	TIMELINE_CATEGORY_IDS,
	TIMELINE_CATEGORY_LABELS,
	TIMELINE_DETAIL_LABELS,
	TIMELINE_DETAIL_MAX,
	TIMELINE_DETAIL_MIN,
	type TimelineCategoryId,
	timelineCategorySupportsGroup,
	timelineSettings,
} from "../../timeline-settings";
import { targetChecked, targetValue } from "../../typed-events";
import { rerender } from "./_shared";

function detailCaption(detail: number, custom: boolean): string {
	if (custom) return "Custom: Uses advanced settings.";
	return `${TIMELINE_DETAIL_LABELS[detail] || TIMELINE_DETAIL_LABELS[TIMELINE_DETAIL_MAX]} preset`;
}

function visibilityButton(id: TimelineCategoryId, label: string, visible: boolean): VNode {
	return (
		<button
			type="button"
			className={`timeline-visibility-btn inline-flex h-7 w-7 flex-shrink-0 cursor-pointer items-center justify-center rounded-md border transition-colors ${
				visible
					? "border-[var(--border)] bg-[var(--surface2)] text-[var(--text-strong)] hover:border-[var(--accent)]"
					: "border-dashed border-[var(--border)] bg-transparent text-[var(--muted)] hover:border-[var(--accent)] hover:text-[var(--text)]"
			}`}
			data-category={id}
			data-visible={visible ? "true" : "false"}
			aria-pressed={visible}
			aria-label={`${visible ? "Hide" : "Show"} ${label}`}
			title={visible ? `Hide ${label}` : `Show ${label}`}
			onClick={() => {
				setTimelineCategorySetting(id, { visible: !visible });
				rerender();
			}}
		>
			<span className={`icon icon-lg ${visible ? "icon-eye" : "icon-eye-off"}`} aria-hidden="true" />
		</button>
	);
}

export function TimelineSection(): VNode {
	const settings = timelineSettings.value;
	const custom = settings.custom;

	return (
		<div className="flex-1 flex flex-col min-w-0 p-4 gap-4 overflow-y-auto">
			<SectionHeading
				title="Timeline"
				subtitle="Choose how much detail appears in the session timeline. Stored in this browser."
			/>

			<div className="max-w-[720px] rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4">
				<div className="text-sm font-medium text-[var(--text-strong)]">Timeline detail</div>
				<p className="mt-1 mb-3 text-xs text-[var(--muted)]">Choose how much detail appears in the session timeline.</p>
				<input
					id="timelineDetailSlider"
					type="range"
					min={TIMELINE_DETAIL_MIN}
					max={TIMELINE_DETAIL_MAX}
					step={1}
					value={settings.detail}
					aria-label="Timeline detail"
					aria-valuetext={
						custom ? "Custom" : TIMELINE_DETAIL_LABELS[settings.detail] || TIMELINE_DETAIL_LABELS[TIMELINE_DETAIL_MAX]
					}
					className="timeline-detail-slider w-full accent-[var(--accent)]"
					onInput={(e) => {
						setTimelineDetail(Number(targetValue(e)));
						rerender();
					}}
				/>
				<div className="mt-1 flex items-center justify-between gap-2 text-xs text-[var(--muted)]">
					<span id="timelineDetailCaption" data-custom={custom ? "true" : "false"}>
						{detailCaption(settings.detail, custom)}
					</span>
					<span className="text-[11px]">
						{TIMELINE_DETAIL_LABELS[TIMELINE_DETAIL_MIN]} → {TIMELINE_DETAIL_LABELS[TIMELINE_DETAIL_MAX]}
					</span>
				</div>

				<details className="timeline-advanced mt-4" open>
					<summary className="cursor-pointer select-none text-xs font-medium text-[var(--text)]">Advanced</summary>
					<div className="mt-3 overflow-hidden rounded-md border border-[var(--border)]">
						<div className="grid grid-cols-[28px_minmax(0,1fr)_48px_48px] items-center gap-1 bg-[var(--surface2)] px-2 py-2 text-[10px] uppercase tracking-normal text-[var(--muted)] sm:grid-cols-[64px_minmax(0,1fr)_64px_64px] sm:gap-2 sm:px-3 sm:text-[11px] sm:tracking-wide">
							<span>
								<span className="sm:hidden">Vis.</span>
								<span className="hidden sm:inline">Visible</span>
							</span>
							<span>Category</span>
							<span className="text-center">Group</span>
							<span className="text-center">Collapse</span>
						</div>
						{TIMELINE_CATEGORY_IDS.map((id) => {
							const label = TIMELINE_CATEGORY_LABELS[id];
							const category = settings.categories[id];
							const supportsGroup = timelineCategorySupportsGroup(id);
							return (
								<div
									key={id}
									className="timeline-category-row grid grid-cols-[28px_minmax(0,1fr)_48px_48px] items-center gap-1 border-t border-[var(--border)] px-2 py-2 sm:grid-cols-[64px_minmax(0,1fr)_64px_64px] sm:gap-2 sm:px-3"
									data-category={id}
								>
									<div className="flex items-center justify-center">
										{visibilityButton(id, label, category.visible)}
									</div>
									<div className="flex min-w-0 items-center">
										<span
											className={`truncate text-sm ${category.visible ? "text-[var(--text)]" : "text-[var(--muted)]"}`}
										>
											{label}
										</span>
									</div>
									<label
										className={`flex items-center justify-center ${supportsGroup ? "cursor-pointer" : "cursor-default opacity-40"}`}
										title={
											supportsGroup ? `Group consecutive ${label} items` : `Grouping is not available for ${label}`
										}
									>
										<input
											type="checkbox"
											className="timeline-group-toggle cursor-pointer accent-[var(--accent)]"
											data-category={id}
											aria-label={`Group ${label}`}
											checked={category.group && supportsGroup}
											disabled={!supportsGroup}
											onChange={(e) => {
												setTimelineCategorySetting(id, { group: targetChecked(e) });
												rerender();
											}}
										/>
									</label>
									<label
										className="flex cursor-pointer items-center justify-center"
										title={`Collapse ${label} items by default`}
									>
										<input
											type="checkbox"
											className="timeline-collapse-toggle cursor-pointer accent-[var(--accent)]"
											data-category={id}
											aria-label={`Collapse ${label}`}
											checked={category.collapse}
											onChange={(e) => {
												setTimelineCategorySetting(id, { collapse: targetChecked(e) });
												rerender();
											}}
										/>
									</label>
								</div>
							);
						})}
					</div>
				</details>
			</div>
		</div>
	);
}
