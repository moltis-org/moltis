//! Host-specific Library layout over Moonbase's editor, journal and workspace.
use std::borrow::Cow;

use moonframe::{
    Moonframe, RootPolicy,
    rust_embed::{EmbeddedFile, RustEmbed},
};

#[derive(RustEmbed)]
#[crate_path = "moonframe::rust_embed"]
#[folder = "knowledge/"]
struct Overrides;

struct Library;

impl RustEmbed for Library {
    fn iter() -> impl Iterator<Item = Cow<'static, str>> {
        moonbase::EmbedFiles::iter()
            .chain(Overrides::iter().filter(|path| moonbase::EmbedFiles::get(path).is_none()))
    }

    fn get(path: &str) -> Option<EmbeddedFile> {
        let mut file = Overrides::get(path).or_else(|| moonbase::EmbedFiles::get(path))?;
        if path == "provider/provider.toml" {
            // Set the vault *before* provider startup. Opening a second vault after
            // startup can seed Commonplace and requires an editor permission.
            let vault = moltis_config::data_dir().join("Knowledge");
            let mut data = file.data.into_owned();
            data.extend_from_slice(
                format!("\nvault = {}\n", serde_json::to_string(&vault).ok()?).as_bytes(),
            );
            file.data = Cow::Owned(data);
        }
        Some(file)
    }
}

pub fn install(app: Moonframe) -> Moonframe {
    app.root(
        moonbase::ENTRY_NAMESPACE,
        moltis_config::data_dir().join("moonbase-entries"),
        RootPolicy::default(),
    )
    .entry_embedded::<Library>(moonbase::ENTRY_NAMESPACE, moonbase::ENTRY_ID)
    .native(moonbase::ENTRY_NAME, || moonbase::NotesProvider::new(None))
}

#[cfg(test)]
pub(crate) fn provider_settings() -> anyhow::Result<toml::Table> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        settings: toml::Table,
    }
    let file =
        Library::get("provider/provider.toml").ok_or_else(|| anyhow::anyhow!("no provider"))?;
    let manifest: Manifest = toml::from_str(std::str::from_utf8(&file.data)?)?;
    Ok(manifest.settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_entry_passes_moonframe_check() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let entries = install(Moonframe::new("knowledge-test")).entry_handle();
        assert!(entries.set_files_dir(dir.path()).is_empty());
        let snapshot = entries.snapshot();
        let entry = &snapshot[moonbase::ENTRY_NAME];
        let options = moonframe::CheckOptions {
            name: Some(moonbase::ENTRY_NAME.into()),
            ..Default::default()
        };
        let diagnostics = moonframe::check_entry(
            entry
                .mod_file()
                .parent()
                .ok_or_else(|| anyhow::anyhow!("no entry directory"))?,
            &RootPolicy::default(),
            &options,
        );
        let errors = diagnostics
            .iter()
            .filter(|d| d.severity == moonframe::Severity::Error)
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert!(errors.is_empty(), "{}", errors.join("\n"));
        Ok(())
    }

    #[test]
    fn knowledge_overlay_keeps_the_editor_and_scopes_writes() -> anyhow::Result<()> {
        let paths = Library::iter().collect::<Vec<_>>();
        for path in [
            "main.luau",
            "components/note-page.luau",
            "components/library-view.luau",
            "components/ask-note.luau",
            "provider/provider.toml",
        ] {
            assert_eq!(paths.iter().filter(|p| **p == path).count(), 1, "{path}");
        }
        let settings = provider_settings()?;
        let vault: std::path::PathBuf = settings["vault"].clone().try_into()?;
        assert_eq!(vault, moltis_config::data_dir().join("Knowledge"));
        let mut writers: Vec<String> = settings["writers"].clone().try_into()?;
        writers.sort_unstable();
        assert_eq!(writers, ["chat", moonbase::ENTRY_NAME]);
        let editors: Vec<String> = settings["editors"].clone().try_into()?;
        assert_eq!(editors, [moonbase::ENTRY_NAME]);
        Ok(())
    }
}
