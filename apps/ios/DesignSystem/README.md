# Moltis iOS design system

The design system lives in [Sources/Design](../Sources/Design). Use native SwiftUI navigation, lists and controls with [MoltisTokens](../Sources/Design/Tokens.swift) for color, spacing, radii and size. Components take display values and actions. The caller owns gateway state, permissions and persistence.

## Settings

The reference screens below use fictional data. The [SwiftUI catalog](../Sources/Design/SettingsCatalog.swift) illustrates composition and navigation in Debug builds. Its rows are examples, not a source of gateway values or capabilities. The [account sheet](../Sources/Views/Account/AccountSettingsListView.swift) uses the shared action row today.

### Landing screen

| Everyday | New gateway | Connect provider |
| --- | --- | --- |
| ![Atlas with pinned model and next run](Settings/everyday.png) | ![Atlas with one setup step complete](Settings/welcome.png) | ![Provider selection and masked key](Settings/connect.png) |

Keep the active gateway name and connection state above settings. Use the same switcher on category screens. When the gateway changes, discard stale results and resolve permissions again. Confirm before discarding unsaved edits.

Show **one** contextual card for unfinished setup or an actionable problem. After setup, use this space for shortcuts selected by the person. A pin opens the same destination as its row and reflects the current gateway. Keep the six categories in a fixed order. Put local controls such as Face ID, appearance, location and notification sounds under **This iPhone**, available even offline.

### Gateway categories

| Assistant & Models | Channels & Voice | Tools & Integrations |
| --- | --- | --- |
| ![Models, agents and cost](Settings/assistant.png) | ![Messaging accounts and audio](Settings/channels.png) | ![Tools by source and permissions](Settings/tools.png) |

| Automation | Security & Access | System & Data |
| --- | --- | --- |
| ![Next run, schedules and history](Settings/automation.png) | ![Authentication and isolation](Settings/security.png) | ![Resource usage and diagnostics](Settings/system.png) |

Use the [web settings inventory](../../../crates/web/ui/src/pages/SettingsPage.tsx) to check coverage when adding destinations. Each destination has one home. Cross-links like Sandboxes in Tools & Integrations open the same editor.

| Category | Web section IDs |
| --- | --- |
| Assistant & Models | `profile`, `agents`, `memory`, `providers` |
| Channels & Voice | `channels`, `voice`, `phone`, `notifications` |
| Tools & Integrations | `tools`, `skills`, `connectors`, `mcp` |
| Automation | `crons`, `heartbeat`, `webhooks`, `hooks` |
| Security & Access | `security`, `vault`, `remote-access`, `ssh`, `network-audit`, `sandboxes` |
| System & Data | `monitoring`, `projects`, `files`, `import`, `nodes`, `environment`, `config`, `logs`, `terminal`, `instrumentation`, `graphql` |

### Finding and changing a value

| Search | Review a gateway change |
| --- | --- |
| <img src="Settings/models.png" width="320" alt="Model settings grouped by category"> | <img src="Settings/choose.png" width="320" alt="Model change showing inheritance and overrides"> |

- Search individual field names and aliases. A result shows its parent, scope and safe summary. Open the matching control and preserve the query on return.
- Local switches can save immediately. For gateway edits, name the target and show the effect on inherited values and overrides. Explain a required restart before saving. Keep drafts on recoverable failures.
- Hide secrets from labels, search, pins, previews and accessibility values. A credential field can report whether a key is configured. Respect the connected user's permissions on every screen.
- Show the difference between unavailable, disconnected and disabled. If a value is stale, say when it was last read. Never infer healthy status from missing data.

### Component choices

| Need | SwiftUI component |
| --- | --- |
| Navigation stack | Use [SettingsRowLabel](../Sources/Design/SettingsComponents.swift) inside a native `NavigationLink`. SwiftUI supplies the chevron. |
| Sheet or existing router | Use `SettingsActionRow` with the same title, symbol, color and optional detail. It supplies its own button and chevron. |
| Pinned shortcut | Place `SettingsPinLabel` inside a link or button. Use two columns at regular sizes and stack at accessibility sizes. |
| Setup or recovery | Use [BannerCard](../Sources/Design/DesignComponents.swift) with one clear next action. |
| Identity and status | Use [SettingsIcon, GlyphTile and StatusPill](../Sources/Design/MoltisDesignPrimitives.swift). Pair color with a symbol or text. |

Use inset grouped lists, system text styles and semantic backgrounds. Keep the 30 pt icon inside a row with a minimum 44 pt tap target. Allow long summaries to move below their title. Use category tints for recognition and the Moltis accent for actions.

### Review

Open the **Everyday settings**, **New gateway** and **Large text** previews in Xcode. Check both appearances, a narrow phone and a long model identifier. In VoiceOver, verify that a row announces the title and value together without reading the decorative icon. The [layout tests](../Tests/SettingsDesignTests.swift) exercise real SwiftUI sizing.
