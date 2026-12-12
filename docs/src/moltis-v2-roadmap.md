# Moltis v2 roadmap

The goal for v2 is a standalone, full-featured Moonframe desktop app. Someone should be able to install one macOS DMG, start a chat, and give Moltis a virtual computer to work in while they keep using their laptop. The same app should manage an always-on Moltis on a remote VM. This page describes the intended experience and the alpha acceptance test. For currently available features, see the [desktop app guide](desktop-app.md).

## Start on one Mac

Open the signed, notarized DMG, drag Moltis to Applications, and choose **Use this Mac**. The app should start its bundled local service, guide the user through model setup, and open chat. A fresh install should work without a separately installed server, CLI, Sheprd app, cloud account, or developer tools. Quitting desktop should leave the local service, active guest, channels, and scheduled jobs running while the Mac is awake.

When a task first needs a computer, offer to set up a virtual Mac. Show the download, disk requirement, progress, and recovery options. The user can keep chatting during setup. Desktop should offer the full Moltis experience, including sessions, models, tools, approvals, channels, scheduling, and settings for the selected server.

## Give sessions a computer of their own

Use Sheprd’s virtual machines as the reference for a Muse-like experience. Moltis should be able to drive the guest browser, download a file, and open it in a native app such as Preview. The user can watch the guest, take control to sign in, then return the same tab or app to Moltis. A handoff pauses queued agent input. Focus, typing, and clipboard activity on the person’s own desktop stay under their control.

The alpha starts with one macOS guest on Apple silicon. Plan for **at most two running macOS guests per physical host**, including slots already occupied by other virtualization apps. Ordinary chat sessions consume no VM slot. A session that needs a Mac app waits when both slots are occupied.

**Linux guests are an option for more simultaneous sessions.** For example, with both macOS guests busy, a third session doing browser-only work could use a Linux guest if its browser and tools meet the task’s needs. Budget RAM for every running or starting guest and leave headroom for the host user. When memory is tight, queue the request and show what it is waiting for. Measure host responsiveness under load before choosing default guest sizes or a parallelism limit. [Apple’s GUI Linux virtualization guide](https://developer.apple.com/documentation/virtualization/running-gui-linux-in-a-virtual-machine-on-a-mac)

## Reach the same session from another device

Pair a phone or second computer with the Mac using an expiring invitation and confirmation on the Mac. Use Sheprd relays for encrypted remote access through an ordinary home network. The laptop owns the conversation and runs its tools. Pairing should survive a desktop-app restart, and revoking a device should end its active connection. When the laptop sleeps, show that the host is offline and reconnect to the same session on wake.

Build native iOS and Android apps inspired by Sheprd mobile, organized around Moltis chats and sessions. Show which server owns each conversation. Support streamed replies, attachments, stop, approvals, and notifications that open the right session. Start with the existing iOS client on cellular, then bring Android and a second desktop through the same pairing and reconnect tests. Extend paired access to watching the guest and explicitly handing over control.

## Run Moltis permanently on a remote VM

From the Mac app, users should be able to switch between their laptop and existing remote instances, or deploy a new one. Start with DigitalOcean. Let the user authorize their account, choose a region and size, review cost, and watch deployment progress. Resume an interrupted deployment against the same Droplet. Add the running server to the same server list and preserve its credentials, sessions, and channel configuration across upgrades.

The remote instance should keep chats, channels, and schedules running when the laptop is off. A step that requires a guest on a sleeping Mac can wait for that Mac while the remote server continues its other work. [Existing VPS deployment guide](deploy-vps.md)

## Connect channels from desktop

Make channel setup part of the full desktop experience for both local and remote instances. For Telegram, aim for **Connect Telegram → approve in Telegram → return to Moltis → exchange a test message**. Show the destination server throughout, verify the bot, and keep sender approval visible. Use OAuth and an app return link where the provider supports them. For Telegram, prototype its managed-bot deep link, decide who operates the manager bot, and verify the return flow on real devices. Keep the existing BotFather token path available for self-hosters. [Current Telegram setup](telegram.md) · [Telegram managed bots](https://core.telegram.org/api/bots/managed-bots)

## Alpha delivery and acceptance

The first three workstreams can proceed in parallel.

| Workstream | First independently testable result |
| --- | --- |
| DMG and local runtime | Install on a clean Mac, send a local chat, quit, and reopen the transcript. |
| Virtual Mac | Install and boot one guest, quit the desktop app, then reattach to that running guest. |
| Sheprd relay access | Load a real session on iPhone and complete a streamed chat turn through a hosted relay. |

Run the shared acceptance test from the packaged DMG on a clean Apple-silicon Mac. Start a chat, have Moltis download a document in the guest browser and open it in Preview while the user types in a host editor, then take and return guest control. Pair a physical iPhone, turn off Wi-Fi, and quit the desktop app with the Mac awake. Over a hosted Sheprd relay, open that same transcript, receive a streamed reply, and answer an approval. Record the DMG version, macOS version, and relay transport.

After alpha, verify the same experience from Android and a second Mac, exercise deployment and channel onboarding on an always-on instance, and evaluate Linux guest concurrency on hardware with different RAM capacities.
