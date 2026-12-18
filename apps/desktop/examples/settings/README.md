# Moltis Settings preview

This standalone Moonframe app opens on Nodes with a docked console. It uses sample
data and a local timer. No Moltis gateway, credentials or user configuration are
needed. Edits, approvals and review notes disappear when you quit. Use sample
values only. Some actions simulate a result with a status message or log entry.

## Run

Use the Moonframe CLI at the revision pinned by Desktop, with GPUI and syntax
enabled. From the Moltis repository root, run

```sh
export MOONFRAME=/absolute/path/to/moonframe
apps/desktop/examples/settings/preview.sh
```

The launcher stages the mod, icons and a copy of the sample configuration from
`crates/config/src/template.rs` in a temporary directory. It runs the host with
`--no-user` and removes the directory on exit. If `MOONFRAME` is unset, it uses
`moonframe` from your path.

## Review

- Search with ⌘F. Press Return in the sidebar to open the first match.
- Use ⌥← and ⌥→ or the toolbar arrows to move between the 52 screens.
- Use the speech bubble for a note and the circle for approval. Click the screen
  counter to copy your review before quitting.
- Drag the console divider, expand Logs, filter by text or level, or scroll back
  to pause following. Jump to live resumes following. The console keeps up to
  300 lines. Click a line to copy it or use Copy for all matching lines.
- In `moltis.toml`, find text, jump to sections, review changes and save to
  memory with ⌘S. This preview does not validate or apply the configuration.

## Verify

Run `apps/desktop/examples/settings/preview.sh --test` with the same host.
This evaluates the navigation, review, sample data, editor and log assertions in
Moonframe. Use `--export /path/to/empty-directory` to stage the app separately.

The standard launcher keeps the host editor colors. The packaged Mac preview
uses a local Moonframe patch for a dark code field in a light window. With
that patch applied to the host, set `MOONFRAME_DARK_EDITOR=1` before launching
or exporting. Long files may show limited syntax coloring.
