//! Bundled skills embedded in the binary at compile time.
//!
//! Skills live in `crates/skills/src/assets/<category>/<name>/SKILL.md` and are
//! committed to the repository. In dev mode (`cargo run`) the module reads
//! directly from the filesystem for instant iteration; in release builds it
//! serves from the [`include_dir!`] embedded copy.
//!
//! This mirrors the three-tier asset strategy in `crates/web/src/assets.rs`.

use std::path::{Path, PathBuf};

use crate::{
    parse,
    types::{SkillMetadata, SkillSource},
};

// ── Embedded assets ─────────────────────────────────────────────────────────

static BUNDLED_ASSETS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/src/assets");

// ── Asset source resolution ─────────────────────────────────────────────────

enum AssetSource {
    /// Read from the filesystem (dev mode: `cargo run`).
    Filesystem(PathBuf),
    /// Read from the compile-time embedded directory.
    Embedded,
}

/// Store for bundled skills. Shared (via `Arc`) between the composite
/// discoverer and the `ReadSkillTool`.
pub struct BundledSkillStore {
    source: AssetSource,
    /// Directory where bundled sidecar files (scripts, templates, etc.)
    /// are materialized on disk so they can be executed by the agent.
    materialize_dir: PathBuf,
}

impl BundledSkillStore {
    /// Create a new store, preferring the filesystem in dev mode.
    #[must_use]
    pub fn new() -> Self {
        let cargo_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/assets");
        let materialize_dir = moltis_config::data_dir().join("bundled-skills");
        let source = if cargo_dir.is_dir() {
            tracing::debug!(path = %cargo_dir.display(), "bundled skills: using filesystem (dev mode)");
            AssetSource::Filesystem(cargo_dir)
        } else {
            tracing::debug!("bundled skills: using embedded assets");
            AssetSource::Embedded
        };
        Self {
            source,
            materialize_dir,
        }
    }

    /// Create a store with a custom materialization directory (for tests).
    ///
    /// Avoids calling [`data_dir()`](moltis_config::data_dir) so tests
    /// do not trigger side effects from the global config.
    #[must_use]
    pub fn with_materialize_dir(materialize_dir: PathBuf) -> Self {
        let cargo_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/assets");
        let source = if cargo_dir.is_dir() {
            AssetSource::Filesystem(cargo_dir)
        } else {
            AssetSource::Embedded
        };
        Self {
            source,
            materialize_dir,
        }
    }

    /// Discover metadata for all bundled skills.
    ///
    /// Walks the assets directory two levels deep (`<category>/<skill>/SKILL.md`),
    /// parses frontmatter, and tags each with [`SkillSource::Bundled`].
    pub fn discover(&self) -> Vec<SkillMetadata> {
        match &self.source {
            AssetSource::Filesystem(dir) => discover_from_fs(dir),
            AssetSource::Embedded => discover_from_embedded(),
        }
    }

    /// Read the full body of a bundled skill by name.
    pub fn read_skill(&self, name: &str) -> Option<String> {
        match &self.source {
            AssetSource::Filesystem(dir) => read_skill_body_fs(dir, name),
            AssetSource::Embedded => read_skill_body_embedded(name),
        }
    }

    /// Read a sidecar file from a bundled skill directory.
    ///
    /// Returns `Some((bytes, is_utf8))` or `None` if the file does not exist.
    pub fn read_sidecar(&self, name: &str, rel_path: &str) -> Option<(Vec<u8>, bool)> {
        match &self.source {
            AssetSource::Filesystem(dir) => read_sidecar_fs(dir, name, rel_path),
            AssetSource::Embedded => read_sidecar_embedded(name, rel_path),
        }
    }

    /// List sidecar files for a bundled skill (references/, templates/, etc.).
    pub fn list_sidecars(&self, name: &str) -> Vec<(String, u64)> {
        match &self.source {
            AssetSource::Filesystem(dir) => list_sidecars_fs(dir, name),
            AssetSource::Embedded => list_sidecars_embedded(name),
        }
    }

    /// Materialize sidecar files for a skill to the configured directory.
    ///
    /// Returns `Some(skill_dir)` if files were written, `None` if the skill
    /// has no sidecars. The returned path is the skill-level directory
    /// (e.g. `<materialize_dir>/<name>/`), so `scripts/maps_client.py`
    /// becomes `<skill_dir>/scripts/maps_client.py`.
    pub fn materialize_sidecars(&self, name: &str) -> Option<PathBuf> {
        self.materialize_sidecars_to(name, &self.materialize_dir)
    }

    /// Materialize sidecar files for a skill to an explicit target directory.
    ///
    /// Returns `Some(target_dir/<name>)` if **all** files were written
    /// successfully, `None` if the skill has no sidecars or any write failed.
    pub fn materialize_sidecars_to(&self, name: &str, target_dir: &Path) -> Option<PathBuf> {
        let sidecars = self.list_sidecars(name);
        if sidecars.is_empty() {
            return None;
        }

        let skill_dir = target_dir.join(name);
        let total = sidecars.len();
        let mut failed = Vec::new();
        for (rel_path, _) in &sidecars {
            let Some((bytes, _)) = self.read_sidecar(name, rel_path) else {
                tracing::warn!(skill = %name, path = %rel_path, "failed to read bundled sidecar");
                failed.push(rel_path.clone());
                continue;
            };
            let target = skill_dir.join(rel_path);
            if let Some(parent) = target.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                tracing::warn!(skill = %name, path = %rel_path, %e, "failed to create sidecar directory");
                failed.push(rel_path.clone());
                continue;
            }
            if let Err(e) = std::fs::write(&target, &bytes) {
                tracing::warn!(skill = %name, path = %rel_path, %e, "failed to write sidecar file");
                failed.push(rel_path.clone());
                continue;
            }
            #[cfg(unix)]
            if rel_path.starts_with("scripts/") {
                use std::os::unix::fs::PermissionsExt;
                if let Err(e) =
                    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                {
                    tracing::warn!(skill = %name, path = %rel_path, %e, "failed to set executable permission");
                    failed.push(rel_path.clone());
                    continue;
                }
            }
        }

        if failed.is_empty() {
            Some(skill_dir)
        } else {
            tracing::warn!(
                skill = %name,
                failed = failed.len(),
                total,
                "some sidecar files could not be materialized"
            );
            None
        }
    }
}

impl Default for BundledSkillStore {
    fn default() -> Self {
        Self::new()
    }
}

// ── Filesystem (dev mode) ───────────────────────────────────────────────────

/// Recursively walk the assets directory for SKILL.md files on the filesystem.
/// Supports arbitrary nesting (e.g. `mlops/training/axolotl/SKILL.md`).
fn discover_from_fs(assets_dir: &Path) -> Vec<SkillMetadata> {
    let mut skills = Vec::new();
    discover_from_fs_recursive(assets_dir, assets_dir, &mut skills);
    skills
}

fn discover_from_fs_recursive(assets_root: &Path, dir: &Path, skills: &mut Vec<SkillMetadata>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if skill_md.is_file() {
            let Ok(content) = std::fs::read_to_string(&skill_md) else {
                continue;
            };
            match parse::parse_metadata(&content, &path) {
                Ok(mut meta) => {
                    meta.source = Some(SkillSource::Bundled);
                    meta.category = category_from_path(assets_root, &path);
                    skills.push(meta);
                },
                Err(e) => {
                    tracing::warn!(path = %skill_md.display(), %e, "failed to parse bundled SKILL.md");
                },
            }
        } else {
            // No SKILL.md here — recurse into subdirectories (category nesting).
            discover_from_fs_recursive(assets_root, &path, skills);
        }
    }
}

/// Extract the top-level category from a skill's path relative to the assets root.
/// e.g. `assets/research/arxiv` → `"research"`, `assets/mlops/training/axolotl` → `"mlops"`.
fn category_from_path(assets_root: &Path, skill_dir: &Path) -> Option<String> {
    let rel = skill_dir.strip_prefix(assets_root).ok()?;
    let first_component = rel.components().next()?;
    Some(first_component.as_os_str().to_string_lossy().into_owned())
}

/// Read SKILL.md body from the filesystem.
fn read_skill_body_fs(assets_dir: &Path, name: &str) -> Option<String> {
    let skill_dir = find_skill_dir_fs(assets_dir, name)?;
    let content = std::fs::read_to_string(skill_dir.join("SKILL.md")).ok()?;
    let skill = parse::parse_skill(&content, &skill_dir).ok()?;
    Some(skill.body)
}

fn read_sidecar_fs(assets_dir: &Path, name: &str, rel_path: &str) -> Option<(Vec<u8>, bool)> {
    let skill_dir = find_skill_dir_fs(assets_dir, name)?;
    let target = skill_dir.join(rel_path);
    // Basic traversal check.
    if !target.starts_with(&skill_dir) {
        return None;
    }
    let bytes = std::fs::read(&target).ok()?;
    let is_utf8 = std::str::from_utf8(&bytes).is_ok();
    Some((bytes, is_utf8))
}

fn list_sidecars_fs(assets_dir: &Path, name: &str) -> Vec<(String, u64)> {
    let Some(skill_dir) = find_skill_dir_fs(assets_dir, name) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for sub in crate::SIDECAR_SUBDIRS {
        let dir = skill_dir.join(sub);
        for entry in walkdir::WalkDir::new(dir)
            .min_depth(1)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
        {
            let Some(rel_path) = relative_sidecar_path(&skill_dir, entry.path()) else {
                continue;
            };
            let bytes = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            out.push((rel_path, bytes));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn relative_sidecar_path(skill_dir: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(skill_dir)
        .ok()?
        .to_str()
        .map(|path| path.replace(std::path::MAIN_SEPARATOR, "/"))
}

/// Recursively find a skill directory by name under the assets tree.
fn find_skill_dir_fs(dir: &Path, name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if dir_name == name && path.join("SKILL.md").is_file() {
            return Some(path);
        }
        // Recurse into subdirectories (category nesting).
        if let Some(found) = find_skill_dir_fs(&path, name) {
            return Some(found);
        }
    }
    None
}

// ── Embedded (release mode) ─────────────────────────────────────────────────

/// Find a file by name among the *direct* files of an embedded directory.
///
/// `include_dir` stores file paths relative to the root of the `include_dir!`
/// tree, not relative to the containing `Dir`. So `dir.get_file("SKILL.md")`
/// fails on subdirectories because it compares `"SKILL.md"` against full paths
/// like `"research/arxiv/SKILL.md"`. This helper matches on the file-name
/// component instead.
fn dir_file_by_name<'a>(
    dir: &'a include_dir::Dir<'static>,
    name: &str,
) -> Option<&'a include_dir::File<'static>> {
    dir.files()
        .find(|f| f.path().file_name().and_then(|n| n.to_str()) == Some(name))
}

/// Recursively walk the embedded `include_dir!` tree for SKILL.md files.
fn discover_from_embedded() -> Vec<SkillMetadata> {
    let mut skills = Vec::new();
    discover_from_embedded_recursive(&BUNDLED_ASSETS, &mut skills);
    skills
}

fn discover_from_embedded_recursive(
    dir: &include_dir::Dir<'static>,
    skills: &mut Vec<SkillMetadata>,
) {
    for sub_dir in dir.dirs() {
        if let Some(skill_md) = dir_file_by_name(sub_dir, "SKILL.md") {
            let Ok(content) = std::str::from_utf8(skill_md.contents()) else {
                continue;
            };
            let synthetic_path =
                PathBuf::from("__bundled__").join(sub_dir.path().to_string_lossy().as_ref());
            match parse::parse_metadata(content, &synthetic_path) {
                Ok(mut meta) => {
                    meta.source = Some(SkillSource::Bundled);
                    // Extract category from first path component (e.g. "research/arxiv" → "research").
                    meta.category = sub_dir
                        .path()
                        .components()
                        .next()
                        .and_then(|c| c.as_os_str().to_str())
                        .map(String::from);
                    skills.push(meta);
                },
                Err(e) => {
                    tracing::warn!(
                        path = %sub_dir.path().display(),
                        %e,
                        "failed to parse embedded bundled SKILL.md"
                    );
                },
            }
        } else {
            // No SKILL.md here — recurse into subdirectories.
            discover_from_embedded_recursive(sub_dir, skills);
        }
    }
}

/// Read SKILL.md body from the embedded directory.
fn read_skill_body_embedded(name: &str) -> Option<String> {
    let skill_dir = find_skill_dir_embedded(name)?;
    let skill_md = dir_file_by_name(skill_dir, "SKILL.md")?;
    let content = std::str::from_utf8(skill_md.contents()).ok()?;
    let synthetic_path =
        PathBuf::from("__bundled__").join(skill_dir.path().to_string_lossy().as_ref());
    let skill = parse::parse_skill(content, &synthetic_path).ok()?;
    Some(skill.body)
}

fn read_sidecar_embedded(name: &str, rel_path: &str) -> Option<(Vec<u8>, bool)> {
    let skill_dir = find_skill_dir_embedded(name)?;
    let file = skill_dir.get_file(skill_dir.path().join(rel_path))?;
    let bytes = file.contents().to_vec();
    let is_utf8 = std::str::from_utf8(&bytes).is_ok();
    Some((bytes, is_utf8))
}

fn list_sidecars_embedded(name: &str) -> Vec<(String, u64)> {
    let Some(skill_dir) = find_skill_dir_embedded(name) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for sub in crate::SIDECAR_SUBDIRS {
        // Use get_dir with the full path since include_dir stores full paths.
        let sub_path = skill_dir.path().join(sub);
        let Some(sub_dir) = skill_dir.dirs().find(|d| d.path() == sub_path) else {
            continue;
        };
        list_sidecars_embedded_recursive(skill_dir.path(), sub_dir, &mut out);
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn list_sidecars_embedded_recursive(
    skill_path: &Path,
    dir: &include_dir::Dir<'static>,
    out: &mut Vec<(String, u64)>,
) {
    out.extend(dir.files().filter_map(|file| {
        let rel_path = relative_sidecar_path(skill_path, file.path())?;
        Some((rel_path, file.contents().len() as u64))
    }));
    for sub_dir in dir.dirs() {
        list_sidecars_embedded_recursive(skill_path, sub_dir, out);
    }
}

/// Recursively find a skill subdirectory by name in the embedded tree.
fn find_skill_dir_embedded(name: &str) -> Option<&'static include_dir::Dir<'static>> {
    find_skill_dir_embedded_recursive(&BUNDLED_ASSETS, name)
}

fn find_skill_dir_embedded_recursive(
    dir: &'static include_dir::Dir<'static>,
    name: &str,
) -> Option<&'static include_dir::Dir<'static>> {
    for sub_dir in dir.dirs() {
        let dir_name = sub_dir
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if dir_name == name && dir_file_by_name(sub_dir, "SKILL.md").is_some() {
            return Some(sub_dir);
        }
        if let Some(found) = find_skill_dir_embedded_recursive(sub_dir, name) {
            return Some(found);
        }
    }
    None
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> BundledSkillStore {
        BundledSkillStore::new()
    }

    fn embedded_store(materialize_dir: PathBuf) -> BundledSkillStore {
        BundledSkillStore {
            source: AssetSource::Embedded,
            materialize_dir,
        }
    }

    // ── Embedded assets ─────────────────────────────────────────────────

    #[test]
    fn embedded_assets_have_skills() {
        // Verify the include_dir! embedded data has skills, independent of
        // the filesystem fallback. This catches build issues where the
        // embedded assets are silently empty at runtime.
        let skills = discover_from_embedded();
        assert!(
            skills.len() >= 90,
            "expected ≥90 embedded skills, got {}",
            skills.len()
        );
        for skill in &skills {
            assert!(
                skill.category.is_some(),
                "embedded skill '{}' has no category",
                skill.name
            );
        }
    }

    #[test]
    fn embedded_skill_body_is_readable() {
        let skills = discover_from_embedded();
        assert!(!skills.is_empty(), "no embedded skills to test");
        let first = &skills[0];
        let body = read_skill_body_embedded(&first.name);
        assert!(
            body.is_some(),
            "embedded skill '{}' body not readable via embedded path",
            first.name
        );
    }

    #[test]
    fn embedded_listed_sidecars_are_readable() {
        let tmp = tempfile::tempdir().unwrap();
        let store = embedded_store(tmp.path().to_path_buf());
        let sidecars = store.list_sidecars("skill-creator");

        assert!(
            sidecars
                .iter()
                .any(|(path, _)| path == "scripts/quick_validate.py"),
            "quick_validate.py must be listed"
        );
        for (path, expected_bytes) in sidecars {
            let (bytes, _) = store
                .read_sidecar("skill-creator", &path)
                .unwrap_or_else(|| panic!("listed sidecar '{path}' must be readable"));
            assert_eq!(
                bytes.len() as u64,
                expected_bytes,
                "size mismatch for {path}"
            );
        }
    }

    #[test]
    fn filesystem_and_embedded_list_nested_sidecars() {
        let assets_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/assets");
        let filesystem = list_sidecars_fs(&assets_dir, "powerpoint");
        let embedded = list_sidecars_embedded("powerpoint");
        let nested_path = "scripts/office/helpers/merge_runs.py";

        assert!(filesystem.iter().any(|(path, _)| path == nested_path));
        assert!(embedded.iter().any(|(path, _)| path == nested_path));
        assert_eq!(filesystem, embedded);
    }

    #[test]
    fn embedded_materialization_preserves_nested_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let store = embedded_store(tmp.path().to_path_buf());
        let skill_dir = store
            .materialize_sidecars("powerpoint")
            .expect("embedded powerpoint sidecars must materialize");
        let nested_path = "scripts/office/helpers/merge_runs.py";
        let materialized = std::fs::read(skill_dir.join(nested_path)).unwrap();
        let (embedded, _) = store.read_sidecar("powerpoint", nested_path).unwrap();

        assert_eq!(materialized, embedded);
    }

    // ── Discovery ───────────────────────────────────────────────────────

    #[test]
    fn bundled_skills_are_discovered() {
        let skills = store().discover();
        assert!(
            skills.len() >= 90,
            "expected ≥90 bundled skills, got {}",
            skills.len()
        );
        for skill in &skills {
            assert_eq!(skill.source, Some(SkillSource::Bundled));
            assert!(!skill.name.is_empty(), "skill has empty name");
            assert!(
                !skill.description.is_empty(),
                "skill {} has empty description",
                skill.name
            );
        }
    }

    #[test]
    fn no_duplicate_skill_names() {
        let skills = store().discover();
        let mut seen = std::collections::HashSet::new();
        for skill in &skills {
            assert!(
                seen.insert(&skill.name),
                "duplicate bundled skill name: {}",
                skill.name
            );
        }
    }

    #[test]
    fn bundled_skills_do_not_include_mcporter() {
        let skills = store().discover();
        assert!(
            skills.iter().all(|skill| skill.name != "mcporter"),
            "Moltis has native MCP tools; mcporter must not be bundled by default"
        );
    }

    #[test]
    fn all_names_pass_validation() {
        let skills = store().discover();
        for skill in &skills {
            assert!(
                parse::validate_name(&skill.name),
                "skill name '{}' fails validation",
                skill.name
            );
        }
    }

    // ── Category ────────────────────────────────────────────────────────

    #[test]
    fn every_bundled_skill_has_category() {
        let skills = store().discover();
        for skill in &skills {
            assert!(
                skill.category.is_some(),
                "skill '{}' has no category",
                skill.name
            );
            assert!(
                !skill.category.as_ref().is_none_or(String::is_empty),
                "skill '{}' has empty category",
                skill.name
            );
        }
    }

    #[test]
    fn known_categories_present() {
        let skills = store().discover();
        let cats: std::collections::HashSet<String> =
            skills.iter().filter_map(|s| s.category.clone()).collect();
        // These categories must exist (from both hermes and openclaw copies).
        for expected in [
            "research",
            "creative",
            "mlops",
            "software-development",
            "productivity",
        ] {
            assert!(
                cats.contains(expected),
                "expected category '{}' not found in {:?}",
                expected,
                cats
            );
        }
    }

    #[test]
    fn category_derived_from_top_level_directory() {
        let skills = store().discover();
        // axolotl lives at mlops/training/axolotl — category should be "mlops"
        let axolotl = skills.iter().find(|s| s.name == "axolotl");
        if let Some(skill) = axolotl {
            assert_eq!(skill.category.as_deref(), Some("mlops"));
        }
        // arxiv lives at research/arxiv — category should be "research"
        let arxiv = skills.iter().find(|s| s.name == "arxiv");
        if let Some(skill) = arxiv {
            assert_eq!(skill.category.as_deref(), Some("research"));
        }
    }

    // ── Origin ──────────────────────────────────────────────────────────

    #[test]
    fn all_bundled_skills_have_origin() {
        let skills = store().discover();
        for skill in &skills {
            assert!(
                skill.origin.is_some(),
                "skill '{}' has no origin metadata",
                skill.name
            );
        }
    }

    #[test]
    fn origin_sources_are_known() {
        let skills = store().discover();
        let sources: std::collections::HashSet<String> = skills
            .iter()
            .filter_map(|s| s.origin.as_ref()?.source.clone())
            .collect();
        // All skills should come from one of our vetted sources.
        for source in &sources {
            assert!(
                source == "hermes-agent" || source == "openclaw" || source == "moltis",
                "unexpected origin source: '{}'",
                source
            );
        }
    }

    // ── Content reading ─────────────────────────────────────────────────

    #[test]
    fn every_bundled_skill_body_is_readable() {
        let s = store();
        let skills = s.discover();
        for skill in &skills {
            let body = s.read_skill(&skill.name);
            assert!(body.is_some(), "skill '{}' body not readable", skill.name);
            assert!(
                !body.as_ref().is_none_or(String::is_empty),
                "skill '{}' has empty body",
                skill.name
            );
        }
    }

    #[test]
    fn missing_skill_returns_none() {
        assert!(store().read_skill("nonexistent-skill-xyz").is_none());
    }

    #[test]
    fn missing_sidecar_returns_none() {
        assert!(store().read_sidecar("arxiv", "nonexistent.md").is_none());
    }

    // ── Materialization ────────────────────────────────────────────

    #[test]
    fn materialize_sidecars_writes_scripts_to_disk() {
        let s = store();
        let tmp = tempfile::tempdir().unwrap();

        // The "maps" skill has scripts/maps_client.py as a sidecar.
        let skill_dir = s
            .materialize_sidecars_to("maps", tmp.path())
            .expect("maps skill should have sidecars to materialize");

        let script = skill_dir.join("scripts/maps_client.py");
        assert!(
            script.exists(),
            "maps_client.py must be materialized at {}",
            script.display()
        );

        // Script content must be non-empty.
        let content = std::fs::read_to_string(&script).unwrap();
        assert!(!content.is_empty(), "materialized script must not be empty");

        // On unix, scripts/ files must be executable.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&script).unwrap().permissions().mode();
            assert!(
                mode & 0o111 != 0,
                "scripts must be executable, got mode {mode:#o}"
            );
        }
    }

    #[test]
    fn materialize_sidecars_returns_none_for_skill_without_sidecars() {
        let s = store();
        let tmp = tempfile::tempdir().unwrap();

        // Find a skill that has no sidecars (e.g. ascii-art).
        let sidecars = s.list_sidecars("ascii-art");
        if sidecars.is_empty() {
            let result = s.materialize_sidecars_to("ascii-art", tmp.path());
            assert!(
                result.is_none(),
                "skill without sidecars should return None"
            );
        }
    }

    #[test]
    fn materialize_sidecars_is_idempotent() {
        let s = store();
        let tmp = tempfile::tempdir().unwrap();

        let dir1 = s.materialize_sidecars_to("maps", tmp.path());
        let dir2 = s.materialize_sidecars_to("maps", tmp.path());
        assert_eq!(
            dir1, dir2,
            "repeated materialization must return the same path"
        );

        // File must still be valid after second write.
        let script = dir2.unwrap().join("scripts/maps_client.py");
        assert!(script.exists());
    }

    // ── Specific skills smoke tests ─────────────────────────────────────

    #[test]
    fn arxiv_skill_metadata() {
        let skills = store().discover();
        let arxiv = skills
            .iter()
            .find(|s| s.name == "arxiv")
            .expect("arxiv should be bundled");
        assert_eq!(arxiv.category.as_deref(), Some("research"));
        assert!(arxiv.description.contains("arXiv"));
        assert_eq!(
            arxiv.origin.as_ref().and_then(|o| o.source.as_deref()),
            Some("hermes-agent")
        );
    }

    #[test]
    fn weather_skill_metadata() {
        let skills = store().discover();
        let weather = skills
            .iter()
            .find(|s| s.name == "weather")
            .expect("weather should be bundled");
        assert_eq!(weather.category.as_deref(), Some("smart-home"));
        assert_eq!(
            weather.origin.as_ref().and_then(|o| o.source.as_deref()),
            Some("openclaw")
        );
    }

    #[test]
    fn himalaya_has_requires() {
        let skills = store().discover();
        let himalaya = skills
            .iter()
            .find(|s| s.name == "himalaya")
            .expect("himalaya should be bundled");
        assert!(
            himalaya.requires.bins.contains(&"himalaya".to_string()),
            "himalaya should require the himalaya binary"
        );
        assert!(
            !himalaya.requires.install.is_empty(),
            "himalaya should have install instructions"
        );
    }

    #[test]
    fn slacrawl_install_metadata_uses_openclaw_sources() {
        let skills = store().discover();
        let slacrawl = skills
            .iter()
            .find(|s| s.name == "slacrawl")
            .expect("slacrawl should be bundled");

        let modules: Vec<&str> = slacrawl
            .requires
            .install
            .iter()
            .filter_map(|install| install.module.as_deref())
            .collect();

        assert_eq!(
            slacrawl.homepage.as_deref(),
            Some("https://github.com/openclaw/slacrawl")
        );
        assert!(
            slacrawl
                .requires
                .install
                .iter()
                .any(|install| install.formula.as_deref() == Some("openclaw/tap/slacrawl"))
        );
        assert!(modules.contains(&"github.com/openclaw/slacrawl/cmd/slacrawl@latest"));
        assert!(
            !slacrawl
                .homepage
                .as_deref()
                .is_some_and(|homepage| { homepage.contains("github.com/vincentkoc/slacrawl") })
        );
        assert!(!slacrawl.requires.install.iter().any(|install| {
            install
                .formula
                .as_deref()
                .is_some_and(|formula| formula.contains("vincentkoc/tap/slacrawl"))
        }));
        assert!(
            !modules
                .iter()
                .any(|module| module.contains("github.com/vincentkoc/slacrawl"))
        );
    }

    #[test]
    fn wacrawl_install_metadata_uses_openclaw_sources() {
        let skills = store().discover();
        let wacrawl = skills
            .iter()
            .find(|s| s.name == "wacrawl")
            .expect("wacrawl should be bundled");

        let modules: Vec<&str> = wacrawl
            .requires
            .install
            .iter()
            .filter_map(|install| install.module.as_deref())
            .collect();

        assert_eq!(
            wacrawl.homepage.as_deref(),
            Some("https://github.com/openclaw/wacrawl")
        );
        assert!(
            wacrawl
                .requires
                .install
                .iter()
                .any(|install| install.formula.as_deref() == Some("openclaw/tap/wacrawl"))
        );
        assert!(modules.contains(&"github.com/openclaw/wacrawl/cmd/wacrawl@latest"));
        assert!(
            !wacrawl
                .homepage
                .as_deref()
                .is_some_and(|homepage| { homepage.contains("github.com/steipete/wacrawl") })
        );
        assert!(!wacrawl.requires.install.iter().any(|install| {
            install
                .formula
                .as_deref()
                .is_some_and(|formula| formula.contains("steipete/tap/wacrawl"))
        }));
        // Load-bearing: `go install` compares the declared module path against the
        // required one, so the pre-rename path fails outright — the repo was renamed
        // into the openclaw org and its go.mod declares `github.com/openclaw/wacrawl`.
        assert!(
            !modules
                .iter()
                .any(|module| module.contains("github.com/steipete/wacrawl"))
        );
    }

    #[test]
    fn webhook_subscriptions_is_moltis_native() {
        let s = store();
        let body = s.read_skill("webhook-subscriptions").expect("should exist");
        // The rewritten skill should reference Moltis RPC, not Hermes CLI.
        assert!(
            body.contains("webhooks.create"),
            "webhook skill should reference Moltis RPC API"
        );
        assert!(
            !body.contains("hermes webhook"),
            "webhook skill should not reference Hermes CLI"
        );
    }

    #[test]
    fn bundled_skills_exclude_expiring_elevenlabs_default_voices() {
        // The 19 ElevenLabs Default voices expiring on December 31, 2026 and
        // their official Infinity voice replacements:
        // https://elevenlabs.io/docs/help-center/product/voices/my-voices/what-are-default-voices
        const EXPIRING_TO_REPLACEMENT: &[(&str, &str, &str, &str)] = &[
            (
                "CwhRBWXzGAHq8TQ4Fs17",
                "Roger",
                "gOupLcAkjEnguROwi4oS",
                "Darian",
            ),
            (
                "EXAVITQu4vr4xnSDxMaL",
                "Sarah",
                "OZ0L6eISlOejga3XjDFt",
                "Talia",
            ),
            (
                "FGY2WhTYpPnrIDTdsKH5",
                "Laura",
                "WQP7cQUF5aAS6Axh5yaa",
                "Elara",
            ),
            (
                "IKne3meq5aSn9XLyUdCD",
                "Charlie",
                "jSuBIjxMKhqIfb0wCK1F",
                "Baxter",
            ),
            (
                "JBFqnCBsd6RMkjVDRZzb",
                "George",
                "6WwXjDDEMyNmFG95zycZ",
                "Eldrin",
            ),
            (
                "N2lVS1w4EtoT3dr4eOWO",
                "Callum",
                "fs2OqxduwXgp9foh2xjK",
                "Callum",
            ),
            (
                "SAz9YHcvj6GT2YYXdXww",
                "River",
                "dvbL7qkNGZY1IqPGZAjM",
                "Elowen",
            ),
            (
                "SOYHLrjzK2X1ezoPC6cr",
                "Harry",
                "10NkTYmU7tSz3Kkl3Lex",
                "Kaelen",
            ),
            (
                "TX3LPaxmHKxFdv7VOQHJ",
                "Liam",
                "ktkP7Nsj67dw2zcplQYt",
                "Lawrence",
            ),
            (
                "Xb7hH8MSUJpSbSDYk0k2",
                "Alice",
                "BFd5oBc2DDna33pSi4Gf",
                "Alicia",
            ),
            (
                "XrExE9yKIg1WjnnlVkGX",
                "Matilda",
                "QtY3JBOUKEB5xzrRfOKc",
                "Maisie",
            ),
            (
                "bIHbv24MWmeRgasZH58o",
                "Will",
                "7QN34D2r3hCNwbOYIeK0",
                "Warren",
            ),
            (
                "cgSgspJ2msm6clMCkdW9",
                "Jessica",
                "g7LVvkPWALzPxOQbF6OE",
                "Jade",
            ),
            (
                "cjVigY5qzO86Huf0OWal",
                "Eric",
                "l7kNoIfnJKPg7779LI2t",
                "Eddie",
            ),
            (
                "iP95p4xoKVk53GoZ742B",
                "Chris",
                "AaOhDHYJ1XLZk74lXhdE",
                "Caleb",
            ),
            (
                "nPczCjzI2devNBz1zQrb",
                "Brian",
                "8dEUmyPMdDdK91vboYih",
                "Sawyer",
            ),
            (
                "onwK4e9ZLuTAKqWW03F9",
                "Daniel",
                "fnYMz3F5gMEDGMWcH1ex",
                "Finley",
            ),
            (
                "pFZP5JQG7iQjIQuC4Bku",
                "Lily",
                "22N9cF8z0o7y23njdyaY",
                "Florence",
            ),
            (
                "pqHfZKP75CvOlQylNhV4",
                "Bill",
                "FrS6cKLB1wg4WYgPa9GW",
                "Wyatt",
            ),
        ];

        fn check_embedded_dir(dir: &include_dir::Dir<'_>, expiring: &[(&str, &str, &str, &str)]) {
            for file in dir.files() {
                if let Some(text) = file.contents_utf8() {
                    for &(expired_id, old_name, ..) in expiring {
                        assert!(
                            !text.contains(expired_id),
                            "bundled skill asset '{}' still contains expiring ElevenLabs Default voice {} ({})",
                            file.path().display(),
                            old_name,
                            expired_id
                        );
                    }
                }
            }
            for subdir in dir.dirs() {
                check_embedded_dir(subdir, expiring);
            }
        }

        // 1. Scan all embedded bundled skill assets (SKILL.md + all sidecars).
        check_embedded_dir(&BUNDLED_ASSETS, EXPIRING_TO_REPLACEMENT);

        // 2. Specifically verify ascii-video/references/inputs.md via the store
        //    (filesystem in dev mode) contains none of the 19 expiring IDs and
        //    includes all 19 official Infinity replacements.
        let s = store();
        let (bytes, is_utf8) = s
            .read_sidecar("ascii-video", "references/inputs.md")
            .expect("ascii-video/references/inputs.md should exist");
        assert!(is_utf8, "ascii-video/references/inputs.md must be UTF-8");
        let inputs_md = String::from_utf8(bytes).expect("valid UTF-8");

        for &(expired_id, old_name, replacement_id, new_name) in EXPIRING_TO_REPLACEMENT {
            assert!(
                !inputs_md.contains(expired_id),
                "ascii-video/references/inputs.md still contains expiring voice {} ({})",
                old_name,
                expired_id
            );
            assert!(
                inputs_md.contains(replacement_id),
                "ascii-video/references/inputs.md is missing official Infinity replacement {} ({}) for {}",
                new_name,
                replacement_id,
                old_name
            );
        }
    }
}
