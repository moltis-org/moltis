import type { VNode } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendRpc } from "../../helpers";
import { connected } from "../../signals";
import { targetChecked, targetValue } from "../../typed-events";

interface Archive {
	source: string;
	title: string;
	count: number | null;
}
interface Chat {
	key: string;
	revision: string;
	title: string;
	messages: number;
	updated: number | null;
	existing: boolean;
}
interface Preview {
	chats: Chat[];
	next: string | null;
	skipped: number;
	failed: number;
}
interface Suggestion {
	id: string;
	key: string;
	text: string;
	title: string;
	category: string;
	mentions: number;
}
interface Report {
	imported: number;
	skipped: number;
	failed: number;
	changed: number;
	memories: number;
	memory_errors: number;
	suggestions: Suggestion[];
	limited: boolean;
}
interface HistoryImportProps {
	onBusy?: (busy: boolean) => void;
	onImported?: () => void;
}
type Range = "All chats" | "Last 30 days" | "Choose chats";

const pageSize = 5;
const saveBatchSize = 64;

function toggle(values: string[], id: string): string[] {
	return values.includes(id) ? values.filter((v) => v !== id) : [...values, id];
}

function importSummary(title: string, r: Report, proposals: Map<string, Suggestion>): string {
	const parts = [title, `${r.imported} imported`, `${r.skipped} skipped`];
	if (r.failed) parts.push(`${r.failed} failed`);
	if (r.changed) parts.push(`${r.changed} changed or missing. Refresh the preview.`);
	if (r.memory_errors) parts.push(`${r.memory_errors} chats could not be reviewed`);
	if (r.limited) parts.push("Showing the first 64 suggestions. Choose fewer chats to see more.");

	for (const item of r.suggestions) {
		const previous = proposals.get(item.id);
		if (previous) previous.mentions += item.mentions;
		else proposals.set(item.id, { ...item, title: item.title === item.text ? title : `${title} · ${item.title}` });
	}
	return parts.join(" · ");
}

export function HistoryImport({ onBusy, onImported }: HistoryImportProps): VNode | null {
	const [sources, setSources] = useState<Archive[]>([]);
	const [selected, setSelected] = useState<string[]>([]);
	const [range, setRange] = useState<Range>("All chats");
	const [pages, setPages] = useState<Record<string, Preview>>({});
	const [picked, setPicked] = useState<string[]>([]);
	const [memory, setMemory] = useState(false);
	const [running, setRunning] = useState("");
	const [results, setResults] = useState<string[]>([]);
	const [ideas, setIdeas] = useState<Suggestion[]>([]);
	const [approved, setApproved] = useState<string[]>([]);
	const [filter, setFilter] = useState("All");
	const [page, setPage] = useState(0);
	const [error, setError] = useState("");
	useEffect(() => {
		if (!connected.value) return;
		let active = true;
		sendRpc<{ sources: Archive[] }>("history.scan", {}).then((res) => {
			if (active && res.ok && res.payload) setSources(res.payload.sources);
		});
		return () => {
			active = false;
		};
	}, [connected.value]);
	if (!sources.length) return null;
	const choosing = range === "Choose chats";
	const archives = sources.filter((s) => selected.includes(s.source));
	const chosen = (source: string) => (pages[source]?.chats ?? []).filter((c) => picked.includes(c.key));
	const overLimit = choosing && archives.some((s) => chosen(s.source).length > 1024);
	const ready = !overLimit && archives.some((s) => !choosing || chosen(s.source).length > 0);

	const counts = new Map<string, number>([["All", ideas.length]]);
	for (const idea of ideas) counts.set(idea.category, (counts.get(idea.category) ?? 0) + 1);
	counts.set("Selected", approved.length);
	const selectedIDs = new Set(approved);
	const filtered = ideas.filter((idea) => {
		if (filter === "Selected") return selectedIDs.has(idea.id);
		return filter === "All" || filter === idea.category;
	});
	const pageCount = Math.max(1, Math.ceil(filtered.length / pageSize));
	const current = Math.min(page, pageCount - 1);
	const visible = filtered.slice(current * pageSize, (current + 1) * pageSize);
	const pageSelected = visible.length > 0 && visible.every((idea) => selectedIDs.has(idea.id));

	function showFilter(name: string): void {
		setFilter(name);
		setPage(0);
	}

	function togglePage(): void {
		const next = new Set(approved);
		for (const { id } of visible) {
			if (pageSelected) next.delete(id);
			else next.add(id);
		}
		setApproved([...next]);
	}

	function busy(label: string): void {
		setRunning(label);
		onBusy?.(!!label);
	}
	async function preview(source: string, more = false): Promise<void> {
		const prior = more ? pages[source] : undefined;
		setError("");
		busy("Looking for chats…");
		try {
			const res = await sendRpc<Preview>("history.preview", { source, after: prior?.next }, 120000);
			if (!(res.ok && res.payload)) {
				setError(res.error?.message || "Could not preview chats. Try again.");
				return;
			}
			const page = res.payload;
			setPages({
				...pages,
				[source]: {
					...page,
					chats: [...(prior?.chats ?? []), ...page.chats],
					skipped: (prior?.skipped ?? 0) + page.skipped,
					failed: (prior?.failed ?? 0) + page.failed,
				},
			});
			if (!more) setPicked(picked.filter((key) => !pages[source]?.chats.some((c) => c.key === key)));
		} finally {
			busy("");
		}
	}
	async function start(): Promise<void> {
		setResults([]);
		setError("");
		const proposals = new Map<string, Suggestion>();
		try {
			for (const { source, title } of archives) {
				const chats = chosen(source);
				if (choosing && !chats.length) continue;
				busy(`Importing ${title}…`);
				const selection = choosing ? Object.fromEntries(chats.map((c) => [c.key, c.revision])) : undefined;
				const res = await sendRpc<Report>(
					"history.import",
					{ source, memory: false, review: { suggest: memory, recent: range === "Last 30 days", selection } },
					600000,
				);
				const r = res.payload;
				if (!(res.ok && r)) {
					setResults((lines) => [...lines, `${title} · ${res.error?.message || "Could not import conversations"}`]);
					continue;
				}
				const line = importSummary(title, r, proposals);
				setResults((lines) => [...lines, line]);
			}
			setIdeas([...proposals.values()].sort((a, b) => a.category.localeCompare(b.category)));
			setApproved([]);
			showFilter("All");
			if (memory && !proposals.size) setResults((lines) => [...lines, "No new memories to review."]);
			onImported?.();
		} finally {
			busy("");
		}
	}
	async function save(): Promise<void> {
		const items = ideas.filter((idea) => selectedIDs.has(idea.id)).map(({ id, key, text }) => ({ id, key, text }));
		setError("");
		const completed = new Set<string>();
		let saved = 0;
		let skipped = 0;
		try {
			// Several sources can yield more than one RPC's worth of approvals.
			for (let offset = 0; offset < items.length; offset += saveBatchSize) {
				const batch = items.slice(offset, offset + saveBatchSize);
				busy(`Saving memories… ${offset} of ${items.length}`);
				const res = await sendRpc<Report>("history.remember", { items: batch }, 120000);
				if (!(res.ok && res.payload)) {
					setError(res.error?.message || "Could not save memories.");
					return;
				}
				const r = res.payload;
				saved += r.memories;
				skipped += r.skipped;
				if (r.memory_errors) {
					setError(`${r.memory_errors} could not be saved. Review your selection and retry.`);
					return;
				}
				for (const { id } of batch) completed.add(id);
			}
		} finally {
			if (saved || skipped) setResults((lines) => [...lines, `${saved} saved · ${skipped} already saved`]);
			if (completed.size) {
				setIdeas(ideas.filter((idea) => !completed.has(idea.id)));
				setApproved(approved.filter((id) => !completed.has(id)));
				showFilter(completed.size === approved.length ? "All" : "Selected");
			}
			busy("");
		}
	}

	return (
		<fieldset className="flex flex-col gap-3 rounded-xl border border-[var(--border)] p-4 min-w-0" disabled={!!running}>
			<legend className="text-sm font-medium px-1">Conversation history</legend>
			{!ideas.length && (
				<>
					<p className="text-xs text-[var(--muted)]">
						Copy chats from this server. Existing conversations stay unchanged.
					</p>
					<div className="flex flex-wrap gap-2">
						{sources.map(({ source, title, count }) => (
							<button
								type="button"
								key={source}
								className={`model-card ${selected.includes(source) ? "selected" : ""}`}
								disabled={!count}
								aria-pressed={selected.includes(source)}
								onClick={() => setSelected(toggle(selected, source))}
							>
								{title} · {count ?? "Unavailable"}
							</button>
						))}
					</div>
					{archives.length > 0 && (
						<div className="flex flex-wrap gap-2">
							{(["All chats", "Last 30 days", "Choose chats"] as const).map((label) => (
								<button
									key={label}
									type="button"
									className={`model-card ${range === label ? "selected" : ""}`}
									aria-pressed={range === label}
									onClick={() => {
										setRange(label);
										if (label === "Choose chats" && archives.length === 1 && !pages[archives[0].source])
											void preview(archives[0].source);
									}}
								>
									{label}
								</button>
							))}
						</div>
					)}
					{range === "Last 30 days" && <p className="text-xs text-[var(--muted)]">Chats without dates are skipped.</p>}
					{choosing &&
						archives.map(({ source, title }) => {
							const page = pages[source];
							return (
								<div key={source} className="flex flex-col gap-2">
									<div className="flex items-center gap-2 text-sm font-medium">
										{title}
										<button
											type="button"
											className="provider-btn provider-btn-secondary"
											onClick={() => preview(source)}
										>
											{page ? "Refresh" : "Preview chats"}
										</button>
									</div>
									{page && (
										<>
											<div className="max-h-64 overflow-y-auto divide-y divide-[var(--border)]">
												{page.chats.map((chat) => (
													<label className="flex items-center gap-3 py-2 text-sm" key={chat.key}>
														<input
															type="checkbox"
															checked={picked.includes(chat.key)}
															onChange={() => setPicked(toggle(picked, chat.key))}
														/>
														<span className="min-w-0 break-words">
															{chat.title}
															<span className="block text-xs text-[var(--muted)]">
																{chat.messages} messages
																{chat.updated ? ` · ${new Date(chat.updated).toLocaleDateString()}` : ""}
																{chat.existing ? " · Already imported" : ""}
															</span>
														</span>
													</label>
												))}
											</div>
											{page.failed + page.skipped > 0 && (
												<p className="text-xs">
													{page.skipped} empty · {page.failed} unreadable
												</p>
											)}
											{page.next && (
												<button
													className="provider-btn provider-btn-secondary"
													type="button"
													onClick={() => preview(source, true)}
												>
													Show more chats
												</button>
											)}
										</>
									)}
								</div>
							);
						})}
					<label className="flex items-center gap-2 text-sm">
						<input type="checkbox" checked={memory} onChange={(e) => setMemory(targetChecked(e))} />
						Suggest memories from my messages
					</label>
					{memory && (
						<p className="text-xs text-[var(--muted)]">
							Review suggestions after import. Only memories you approve are saved.
						</p>
					)}
					{overLimit && <p role="alert">Choose up to 1,024 chats per source at a time.</p>}
					<div>
						<button type="button" className="provider-btn" disabled={!ready || !!running} onClick={start}>
							{running || "Import conversations"}
						</button>
					</div>
				</>
			)}
			<div role="status" className="text-xs">
				{results.map((line, i) => (
					<div key={line + i}>{line}</div>
				))}
			</div>
			{ideas.length > 0 && (
				<>
					<h3 className="text-sm font-semibold">
						Review suggested memories ({approved.length} of {ideas.length} selected)
					</h3>
					<p className="text-xs text-[var(--muted)]">
						Choose or edit details to remember. Saved text may go to your embedding provider.
					</p>
					<div className="flex flex-wrap gap-2">
						{[...counts].map(([name, count]) => (
							<button
								type="button"
								key={name}
								aria-pressed={filter === name}
								className={`model-card ${filter === name ? "selected" : ""}`}
								onClick={() => showFilter(name)}
							>
								{name} · {count}
							</button>
						))}
					</div>
					<div className="flex items-center justify-between gap-2">
						<span className="text-xs text-[var(--muted)]">
							{visible.length
								? `Showing ${current * pageSize + 1}–${current * pageSize + visible.length} of ${filtered.length}`
								: "No memories selected yet."}
						</span>
						<button
							type="button"
							className="provider-btn provider-btn-secondary"
							disabled={!visible.length}
							onClick={togglePage}
						>
							{pageSelected ? "Clear page" : "Select page"}
						</button>
					</div>
					<div className="flex flex-col gap-3">
						{visible.map((idea) => (
							<div key={idea.id} className="flex items-center gap-3">
								<input
									type="checkbox"
									aria-label={`Remember ${idea.text}`}
									checked={selectedIDs.has(idea.id)}
									onChange={() => setApproved(toggle(approved, idea.id))}
								/>
								<div className="flex flex-col gap-1 flex-1 min-w-0">
									<span className="text-xs text-[var(--muted)] truncate">
										{idea.category} · {idea.title}
										{idea.mentions > 1 ? ` · ${idea.mentions} mentions` : ""}
									</span>
									<input
										type="text"
										className="rounded-lg border border-[var(--border)] bg-transparent p-2 text-sm"
										aria-label={`Edit ${idea.category}`}
										value={idea.text}
										onInput={(e) => {
											const text = targetValue(e);
											setIdeas(ideas.map((v) => (v.id === idea.id ? { ...v, text } : v)));
										}}
									/>
								</div>
							</div>
						))}
					</div>
					{pageCount > 1 && (
						<div className="flex items-center justify-between gap-2">
							<button
								type="button"
								className="provider-btn provider-btn-secondary"
								disabled={current === 0}
								onClick={() => setPage(current - 1)}
							>
								Previous
							</button>
							<span className="text-xs">
								Page {current + 1} of {pageCount}
							</span>
							<button
								type="button"
								className="provider-btn provider-btn-secondary"
								disabled={current + 1 === pageCount}
								onClick={() => setPage(current + 1)}
							>
								Next
							</button>
						</div>
					)}
					<div className="flex flex-wrap gap-2">
						<button
							type="button"
							className="provider-btn"
							disabled={!approved.length || ideas.some((i) => selectedIDs.has(i.id) && !i.text.trim())}
							onClick={save}
						>
							{running || `Save selected memories (${approved.length})`}
						</button>
						<button
							type="button"
							className="provider-btn provider-btn-secondary"
							onClick={() => {
								setIdeas([]);
								setError("");
							}}
						>
							Skip remaining
						</button>
					</div>
				</>
			)}
			{error && (
				<p role="alert" className="text-sm">
					{error}
				</p>
			)}
		</fieldset>
	);
}
