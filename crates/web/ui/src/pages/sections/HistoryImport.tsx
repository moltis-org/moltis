import type { VNode } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendRpc } from "../../helpers";
import { connected } from "../../signals";
import { targetChecked } from "../../typed-events";

interface Archive {
	source: string;
	title: string;
	count: number | null;
}
interface Report {
	imported: number;
	skipped: number;
	failed: number;
	memories: number;
	memory_errors: number;
}

interface HistoryImportProps {
	onBusy?: (busy: boolean) => void;
	// Only the main app has the chat DOM required by the sessions module.
	onImported?: () => void;
}

export function HistoryImport({ onBusy, onImported }: HistoryImportProps): VNode | null {
	const [sources, setSources] = useState<Archive[]>([]);
	const [selected, setSelected] = useState<string[]>([]);
	const [memory, setMemory] = useState(false);
	const [running, setRunning] = useState("");
	const [results, setResults] = useState<string[]>([]);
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

	async function start(): Promise<void> {
		onBusy?.(true);
		setResults([]);
		try {
			for (const { source, title } of sources.filter((item) => selected.includes(item.source))) {
				setRunning(title);
				const res = await sendRpc<Report>("history.import", { source, memory }, 600000);
				const r = res.payload;
				const summary =
					res.ok && r
						? `${r.imported} imported · ${r.skipped} skipped · ${r.failed} failed${memory ? ` · ${r.memories} memory notes · ${r.memory_errors} note errors` : ""}`
						: res.error?.message || "Could not import conversations";
				setResults((lines) => [...lines, `${title} · ${summary}`]);
			}
			onImported?.();
		} finally {
			setRunning("");
			onBusy?.(false);
		}
	}

	return (
		<fieldset className="flex flex-col gap-3 rounded-xl border border-[var(--border)] p-4 min-w-0" disabled={!!running}>
			<legend className="text-sm font-medium px-1">Conversation history</legend>
			<p className="text-xs text-[var(--muted)]">
				Copy chats from this server into your session list. Existing chats stay unchanged.
			</p>
			<div className="flex flex-wrap gap-2">
				{sources.map(({ source, title, count }) => {
					const checked = selected.includes(source);
					return (
						<button
							type="button"
							key={source}
							className={`model-card ${checked ? "selected" : ""}`}
							disabled={!count}
							aria-pressed={checked}
							onClick={() => setSelected((prev) => (checked ? prev.filter((v) => v !== source) : [...prev, source]))}
						>
							{title} · {count ?? "Unavailable"}
						</button>
					);
				})}
			</div>
			<label className="flex items-center gap-2 text-sm">
				<input type="checkbox" checked={memory} onChange={(e) => setMemory(targetChecked(e))} />
				Build memory from my past messages
			</label>
			{memory && (
				<p className="text-xs text-[var(--muted)]">
					Short excerpts may include personal information. Moltis saves them separately and may send them to your
					configured embedding provider.
				</p>
			)}
			<div>
				<button type="button" className="provider-btn" disabled={!selected.length || !!running} onClick={start}>
					{running ? `Importing ${running}…` : "Import conversations"}
				</button>
			</div>
			<div role="status" className="text-xs">
				{results.map((line) => (
					<div key={line}>{line}</div>
				))}
			</div>
		</fieldset>
	);
}
