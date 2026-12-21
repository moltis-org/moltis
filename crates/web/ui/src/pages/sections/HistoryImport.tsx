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
			if (memory && !proposals.size) setResults((lines) => [...lines, "No new memories to review."]);
			onImported?.();
		} finally {
			busy("");
		}
	}
	async function save(): Promise<void> {
		const items = ideas.filter((idea) => approved.includes(idea.id)).map(({ id, key, text }) => ({ id, key, text }));
		setError("");
		busy("Saving memories…");
		try {
			const res = await sendRpc<Report>("history.remember", { items }, 120000);
			if (!(res.ok && res.payload)) {
				setError(res.error?.message || "Could not save memories.");
				return;
			}
			const r = res.payload;
			setResults((lines) => [...lines, `${r.memories} saved · ${r.skipped} already saved`]);
			if (r.memory_errors) {
				setError(`${r.memory_errors} could not be saved. Review your selection and retry.`);
				return;
			}
			setIdeas(ideas.filter((idea) => !approved.includes(idea.id)));
			setApproved([]);
		} finally {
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
					<div className="flex flex-col gap-3 max-h-72 overflow-y-auto">
						{ideas.map((idea) => (
							<div key={idea.id} className="flex items-center gap-3">
								<input
									type="checkbox"
									aria-label={`Remember ${idea.text}`}
									checked={approved.includes(idea.id)}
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
					<div className="flex flex-wrap gap-2">
						<button
							type="button"
							className="provider-btn"
							disabled={
								!approved.length || approved.length > 64 || ideas.some((i) => approved.includes(i.id) && !i.text.trim())
							}
							onClick={save}
						>
							{running || "Save selected memories"}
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
					{approved.length > 64 && <p>Save up to 64 memories at a time.</p>}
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
