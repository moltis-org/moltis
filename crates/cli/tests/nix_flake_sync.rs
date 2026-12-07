#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

/// Extract `source -> [crate-version, ...]` for every `git+` dependency in `Cargo.lock`.
fn parse_git_deps_from_cargo_lock(lock: &str) -> BTreeMap<String, Vec<String>> {
    let mut by_source: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for block in lock.split("[[package]]").skip(1) {
        let mut name = None;
        let mut version = None;
        let mut source = None;
        for line in block.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("name = \"") {
                name = rest.strip_suffix('"');
            } else if let Some(rest) = trimmed.strip_prefix("version = \"") {
                version = rest.strip_suffix('"');
            } else if let Some(rest) = trimmed.strip_prefix("source = \"") {
                source = rest.strip_suffix('"');
            }
        }
        if let (Some(name), Some(version), Some(source)) = (name, version, source)
            && source.starts_with("git+")
        {
            by_source
                .entry(source.to_string())
                .or_default()
                .push(format!("{name}-{version}"));
        }
    }
    by_source
}

/// Extract keys from `outputHashes = { ... };` in `flake.nix`.
fn parse_flake_output_hashes(flake: &str) -> BTreeMap<String, String> {
    let mut hashes = BTreeMap::new();
    let Some(start) = flake.find("outputHashes") else {
        return hashes;
    };
    let rest = &flake[start..];
    let Some(open) = rest.find('{') else {
        return hashes;
    };
    let body = &rest[open + 1..];
    let Some(close) = body.find('}') else {
        return hashes;
    };
    for line in body[..close].lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        let key = lhs.trim().trim_matches('"');
        let val = rhs.trim().trim_end_matches(';').trim().trim_matches('"');
        if !key.is_empty() && !val.is_empty() {
            hashes.insert(key.to_string(), val.to_string());
        }
    }
    hashes
}

#[test]
fn flake_output_hashes_cover_all_cargo_lock_git_repos() {
    let root = workspace_root();
    let cargo_lock = std::fs::read_to_string(root.join("Cargo.lock")).expect("read Cargo.lock");
    let flake_nix = std::fs::read_to_string(root.join("flake.nix")).expect("read flake.nix");

    let git_repos = parse_git_deps_from_cargo_lock(&cargo_lock);
    assert!(
        !git_repos.is_empty(),
        "expected git dependencies in Cargo.lock"
    );

    let output_hashes = parse_flake_output_hashes(&flake_nix);
    let mut covered_keys = BTreeSet::new();

    for (source, crates) in &git_repos {
        let matched = crates.iter().find(|k| output_hashes.contains_key(*k));
        let key = matched.unwrap_or_else(|| {
            panic!(
                "flake.nix cargoLock.outputHashes is missing a hash for git dependency {source} \
                 (expected one of: {crates:?})"
            )
        });
        let hash = &output_hashes[key];
        assert!(
            hash.starts_with("sha256-") && hash.len() >= 40,
            "flake.nix outputHashes[{key:?}] must be a valid sha256 SRI hash, got {hash:?}"
        );
        covered_keys.insert(key.clone());
    }

    // Ensure no stale entries remain in flake.nix for removed git dependencies.
    for key in output_hashes.keys() {
        assert!(
            covered_keys.contains(key),
            "stale flake.nix cargoLock.outputHashes entry {key:?} not present in Cargo.lock"
        );
    }
}

#[test]
fn flake_stages_required_embedded_web_assets() {
    let root = workspace_root();
    let flake_nix = std::fs::read_to_string(root.join("flake.nix")).expect("read flake.nix");

    for required in [
        "moltis-web-assets",
        "crates/web/src/assets/dist",
        "crates/web/src/assets/css/style.css",
        "crates/web/src/assets/style.css",
        "crates/web/src/assets/sw.js",
    ] {
        assert!(
            flake_nix.contains(required),
            "flake.nix must build and stage {required:?} for embedded-assets builds"
        );
    }
}
