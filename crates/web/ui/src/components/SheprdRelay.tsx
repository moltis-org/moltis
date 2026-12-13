import type { VNode } from "preact";
import { useEffect, useState } from "preact/hooks";

interface RelayStatus {
	phase:
		| "unavailable"
		| "auth_required"
		| "off"
		| "starting"
		| "inviting"
		| "activating"
		| "confirm"
		| "connecting"
		| "online"
		| "failed";
	id?: string;
	qr?: string;
	code?: string;
	device?: string;
}

type Action = "pair" | "approve" | "cancel" | "revoke" | "retry";

async function request(action?: Action, id?: string): Promise<RelayStatus> {
	const response = await fetch("/api/sheprd-relay/status", {
		cache: "no-store",
		...(action && {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ action, id }),
		}),
	});
	if (response.status === 403 || response.status === 401)
		throw new Error("Sign in as an administrator on the gateway host.");
	if (response.status === 404 || !response.headers.get("content-type")?.includes("application/json"))
		return { phase: "unavailable" };
	if (!response.ok) throw new Error("Relay status changed or the request failed. Refresh and try again.");
	return response.json();
}

const messages: Record<RelayStatus["phase"], string> = {
	unavailable: "This gateway needs the Moltis relay helper. You can still use Tailscale.",
	auth_required: "Set up gateway authentication before pairing a device.",
	off: "Relay is off. Use a client that supports Moltis relay pairing.",
	starting: "Contacting Sheprd…",
	inviting: "Scan this one-time invitation within two minutes. Keep it private.",
	activating: "Waiting for the device to acknowledge pairing…",
	connecting: "Connecting to Sheprd…",
	online: "Listening for your paired device.",
	failed: "Relay connection failed. Check your network and try again.",
	confirm: "Approve only if both devices show this code",
};

export function SheprdRelay(): VNode {
	const [status, setStatus] = useState<RelayStatus>();
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	useEffect(() => {
		if (busy || error || status?.phase === "unavailable" || status?.phase === "auth_required") return;
		let active = true;
		const timer = setTimeout(
			() => {
				request()
					.then((data) => {
						if (active) setStatus(data);
					})
					.catch(() => {
						if (active) {
							setStatus(undefined);
							setError("Could not load Sheprd Relay. Check your local administrator connection.");
						}
					});
			},
			status ? (status.phase === "online" || status.phase === "off" ? 10000 : 1500) : 0,
		);
		return () => {
			active = false;
			clearTimeout(timer);
		};
	}, [busy, status, error]);

	async function change(action?: Action): Promise<void> {
		setBusy(true);
		setError("");
		try {
			setStatus(await request(action, status?.id));
		} catch (err) {
			setStatus(undefined);
			setError(err instanceof Error ? err.message : "Relay request failed.");
		} finally {
			setBusy(false);
		}
	}

	const phase = status?.phase;
	return (
		<section className="flex flex-col gap-3 text-sm">
			<h3 className="font-medium">Sheprd Relay</h3>
			<p className="text-xs text-[var(--muted)] leading-relaxed">
				Pair a device for encrypted access to private chats, even outside your tailnet. Your gateway connects out to
				Sheprd while pairing or paired. Tailscale stays unchanged. On iOS 26 or later, scan the QR code with Camera and
				tap Pair with Mac.
			</p>
			<div aria-live="polite">
				{error || (phase ? messages[phase] : "Checking relay…")}
				{phase === "confirm" && <strong className="font-mono"> {status?.code}</strong>}
			</div>
			{phase === "inviting" && status?.qr && (
				<img
					className="w-72 max-w-full"
					alt="Moltis pairing invitation"
					src={`data:image/svg+xml;base64,${status.qr}`}
				/>
			)}
			{status?.device && <span className="font-mono text-xs break-all">Device {status.device}</span>}
			<div className="flex flex-wrap gap-2">
				{(phase === "off" || (phase === "failed" && !status?.device)) && (
					<button type="button" className="provider-btn" disabled={busy} onClick={() => change("pair")}>
						Pair a device
					</button>
				)}
				{phase === "confirm" && (
					<button type="button" className="provider-btn" disabled={busy} onClick={() => change("approve")}>
						Codes match, approve
					</button>
				)}
				{(phase === "starting" || phase === "inviting" || phase === "confirm") && (
					<button
						type="button"
						className="provider-btn provider-btn-secondary"
						disabled={busy}
						onClick={() => change("cancel")}
					>
						Cancel pairing
					</button>
				)}
				{phase === "failed" && status?.device && (
					<button type="button" className="provider-btn" disabled={busy} onClick={() => change("retry")}>
						Reconnect
					</button>
				)}
				{status?.device && (
					<button
						type="button"
						className="provider-btn provider-btn-danger"
						disabled={busy}
						onClick={() => change("revoke")}
					>
						Revoke device
					</button>
				)}
				{error && (
					<button type="button" className="provider-btn" disabled={busy} onClick={() => change()}>
						Refresh
					</button>
				)}
			</div>
		</section>
	);
}
