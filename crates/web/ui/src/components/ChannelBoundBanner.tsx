// ── ChannelBoundBanner Preact component ──────────────────────
//
// Prominently warns the operator when viewing a channel-bound session so a
// bound group/DM chat is never mistaken for a private web session. Also mounts
// the shared ConfirmDialog used for first-send channel delivery confirmation.

import type { VNode } from "preact";
import { useCallback, useEffect, useState } from "preact/hooks";
import { sendRpc } from "../helpers";
import {
	channelBindingLabel,
	fetchSessions,
	isActiveChannelBoundSession,
	isChannelUnbindableSession,
	parseChannelBinding,
	startNewSession,
} from "../sessions";
import * as S from "../state";
import { sessionStore } from "../stores/session-store";
import { ConfirmDialog, showToast } from "../ui";

const DEFAULT_CHAT_PLACEHOLDER = "Type a message...";

export function ChannelBoundBanner(): VNode {
	const session = sessionStore.activeSession.value;
	// Subscribe to plain-field updates (channelBinding, activeChannel) on the session.
	const _dataVersion = session?.dataVersion.value || 0;
	const currentKey = sessionStore.activeSessionKey.value;
	const [unbinding, setUnbinding] = useState(false);

	const meta = session ? session.toMeta() : null;
	const binding = meta ? parseChannelBinding(meta) : null;
	const label = meta ? channelBindingLabel(meta) : "";
	const isActive = meta ? isActiveChannelBoundSession(meta) : false;
	const canUnbind = meta ? isChannelUnbindableSession(meta) : false;

	useEffect(() => {
		const input = S.chatInput as HTMLTextAreaElement | null;
		if (!input) return;
		if (binding && isActive) {
			input.placeholder = label
				? `Message ${label} (replies delivered to channel)...`
				: "Message channel-bound session (replies delivered to channel)...";
		} else {
			input.placeholder = DEFAULT_CHAT_PLACEHOLDER;
		}
		return () => {
			const el = S.chatInput as HTMLTextAreaElement | null;
			if (el) el.placeholder = DEFAULT_CHAT_PLACEHOLDER;
		};
	}, [binding, isActive, label, _dataVersion]);

	const onRelease = useCallback(() => {
		if (!(session && canUnbind) || unbinding) return;
		setUnbinding(true);
		sendRpc("sessions.patch", { key: currentKey, channelBinding: null })
			.then((res) => {
				if (!res?.ok) {
					showToast((res?.error as { message?: string })?.message || "Failed to release channel", "error");
					return;
				}
				showToast(
					label
						? `Released from ${label}. Tools and private context are available here again.`
						: "Released from its channel. Tools and private context are available here again.",
					"success",
				);
				fetchSessions();
			})
			.finally(() => setUnbinding(false));
	}, [canUnbind, currentKey, label, session, unbinding]);

	const onNewPrivateSession = useCallback(() => {
		startNewSession();
	}, []);

	return (
		<>
			{binding && (
				<div
					role="status"
					aria-label="Channel-bound session warning"
					data-testid="channel-bound-banner"
					data-channel-active={isActive ? "true" : "false"}
					className="flex flex-wrap items-center justify-between gap-2 px-4 py-2 text-xs border-b border-[color-mix(in_srgb,var(--warn)_35%,var(--border))] bg-[color-mix(in_srgb,var(--warn)_10%,var(--surface))] text-[var(--text)]"
				>
					<div className="flex items-start gap-2 min-w-0 flex-1">
						<span className="icon icon-sm icon-warn-triangle shrink-0 mt-0.5 text-[var(--warn)]" aria-hidden="true" />
						<div className="min-w-0 leading-relaxed">
							<span className="font-semibold text-[var(--warn)]">
								{label ? `Channel-bound session (${label})` : "Channel-bound session"}
							</span>
							<span className="text-[var(--muted)]"> — </span>
							<span>
								{isActive
									? "Replies sent here will be delivered to this chat (subject to channel access policy) and run without tools or private context."
									: "Bound to a channel chat and runs without tools or private context. Another session is active for this chat, so replies stay local."}
							</span>
						</div>
					</div>
					<div className="flex items-center gap-2 shrink-0">
						{canUnbind ? (
							<button
								type="button"
								className="provider-btn provider-btn-secondary provider-btn-sm"
								data-testid="channel-bound-banner-release"
								disabled={unbinding}
								onClick={onRelease}
							>
								{unbinding ? "Releasing…" : "Release channel"}
							</button>
						) : (
							<button
								type="button"
								className="provider-btn provider-btn-secondary provider-btn-sm"
								data-testid="channel-bound-banner-new-session"
								onClick={onNewPrivateSession}
							>
								New private session
							</button>
						)}
					</div>
				</div>
			)}
			<ConfirmDialog />
		</>
	);
}
