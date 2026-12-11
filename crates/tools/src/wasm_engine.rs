#[cfg(feature = "wasm")]
use std::{
    collections::HashMap,
    sync::{RwLock, RwLockReadGuard, RwLockWriteGuard},
};

#[cfg(feature = "wasm")]
use anyhow::Result;
#[cfg(feature = "wasm")]
use sha2::{Digest, Sha256};
#[cfg(feature = "wasm")]
use wasmtime_wasi::WasiView;

#[cfg(feature = "wasm")]
use crate::wasm_component::{HttpHostImpl, add_http_outgoing_handler_to_linker};

#[cfg(feature = "wasm")]
type ComponentCache = HashMap<[u8; 32], wasmtime::component::Component>;

/// Shared Wasmtime engine for component-model and core module compilation.
///
/// Components are cached in-memory by SHA-256 of the original bytes.
#[cfg(feature = "wasm")]
pub struct WasmComponentEngine {
    engine: wasmtime::Engine,
    component_cache: RwLock<ComponentCache>,
}

#[cfg(feature = "wasm")]
impl WasmComponentEngine {
    pub fn new(memory_reservation: Option<u64>) -> Result<Self> {
        let mut wasm_config = wasmtime::Config::new();
        wasm_config.wasm_component_model(true);
        wasm_config.consume_fuel(true);
        wasm_config.epoch_interruption(true);

        if let Some(bytes) = memory_reservation {
            wasm_config.memory_reservation(bytes);
        }

        let engine = wasmtime::Engine::new(&wasm_config)?;
        Ok(Self {
            engine,
            component_cache: RwLock::new(HashMap::new()),
        })
    }

    #[must_use]
    pub fn engine(&self) -> &wasmtime::Engine {
        &self.engine
    }

    pub fn compile_component(&self, wasm_bytes: &[u8]) -> Result<wasmtime::component::Component> {
        let hash = hash_component_bytes(wasm_bytes);

        if let Some(component) = self.read_cache().get(&hash) {
            return Ok(component.clone());
        }

        let compiled = wasmtime::component::Component::new(&self.engine, wasm_bytes)?;
        let mut cache = self.write_cache();
        if let Some(existing) = cache.get(&hash) {
            return Ok(existing.clone());
        }
        cache.insert(hash, compiled.clone());
        Ok(compiled)
    }

    /// Deserialize a pre-compiled component (AOT `.cwasm`).
    ///
    /// # Safety
    /// The `precompiled` bytes **must** come from a trusted source — typically
    /// `include_bytes!` of a `.cwasm` produced by `Engine::precompile_component`
    /// with the **same** `wasmtime::Config`.
    ///
    /// # Errors
    /// Returns an error if deserialization fails (e.g. config mismatch).
    #[allow(unsafe_code)]
    pub unsafe fn deserialize_component(
        &self,
        precompiled: &[u8],
    ) -> Result<wasmtime::component::Component> {
        let hash = hash_component_bytes(precompiled);
        if let Some(component) = self.read_cache().get(&hash) {
            return Ok(component.clone());
        }

        // SAFETY: caller guarantees `precompiled` bytes originate from a
        // trusted `Engine::precompile_component` invocation with compatible config.
        let component =
            unsafe { wasmtime::component::Component::deserialize(&self.engine, precompiled)? };

        let mut cache = self.write_cache();
        if let Some(existing) = cache.get(&hash) {
            return Ok(existing.clone());
        }
        cache.insert(hash, component.clone());
        Ok(component)
    }

    pub fn compile_module(&self, wasm_bytes: &[u8]) -> Result<wasmtime::Module> {
        wasmtime::Module::new(&self.engine, wasm_bytes)
    }

    pub fn create_http_linker<T>(
        &self,
        host_getter: fn(&mut T) -> &mut HttpHostImpl,
    ) -> Result<wasmtime::component::Linker<T>>
    where
        T: WasiView + 'static,
    {
        let mut linker = wasmtime::component::Linker::new(&self.engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        add_http_outgoing_handler_to_linker(&mut linker, host_getter)?;
        Ok(linker)
    }

    fn read_cache(&self) -> RwLockReadGuard<'_, ComponentCache> {
        self.component_cache
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write_cache(&self) -> RwLockWriteGuard<'_, ComponentCache> {
        self.component_cache
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[cfg(test)]
    fn component_cache_len(&self) -> usize {
        self.read_cache().len()
    }
}

#[cfg(feature = "wasm")]
pub fn hash_component_bytes(wasm_bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(wasm_bytes);
    let mut hash = [0_u8; 32];
    hash.copy_from_slice(&digest);
    hash
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(all(test, feature = "wasm"))]
mod tests {
    use std::sync::Arc;

    use super::WasmComponentEngine;

    fn component_a() -> &'static [u8] {
        b"(component (core module))"
    }

    fn component_b() -> &'static [u8] {
        b"(component (core module) (core module))"
    }

    fn module_a() -> &'static [u8] {
        b"(module (func (export \"_start\")))"
    }

    #[test]
    fn compile_component_round_trip_and_cache_hit() {
        let engine = WasmComponentEngine::new(None).unwrap();
        let first = engine.compile_component(component_a()).unwrap();
        let second = engine.compile_component(component_a()).unwrap();

        assert_eq!(first.image_range(), second.image_range());
        assert_eq!(engine.component_cache_len(), 1);
    }

    #[test]
    fn compile_component_different_bytes_different_entries() {
        let engine = WasmComponentEngine::new(None).unwrap();
        engine.compile_component(component_a()).unwrap();
        engine.compile_component(component_b()).unwrap();

        assert_eq!(engine.component_cache_len(), 2);
    }

    #[test]
    fn compile_module_core_wasm() {
        let engine = WasmComponentEngine::new(None).unwrap();
        let module = engine.compile_module(module_a()).unwrap();
        assert!(!module.exports().collect::<Vec<_>>().is_empty());
    }

    #[test]
    fn compile_component_concurrent_access() {
        let engine = Arc::new(WasmComponentEngine::new(None).unwrap());
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let engine = Arc::clone(&engine);
                std::thread::spawn(move || {
                    let component = engine.compile_component(component_a()).unwrap();
                    assert!(!component.image_range().is_empty());
                })
            })
            .collect();

        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(engine.component_cache_len(), 1);
    }

    #[test]
    fn large_br_table_jumps_to_exact_target() {
        // Regression coverage for Cranelift large `br_table` miscompilation
        // (wasmtime < 36.0.19, Dependabot alert #197).
        const TARGETS: usize = 300;
        let mut wat =
            String::from("(module (func (export \"dispatch\") (param i32) (result i32)\n");
        for i in (0..=TARGETS).rev() {
            wat.push_str(&format!("  (block $b{i}\n"));
        }
        wat.push_str("    (local.get 0)\n    (br_table");
        for i in 0..TARGETS {
            wat.push_str(&format!(" $b{i}"));
        }
        wat.push_str(&format!(" $b{TARGETS})\n"));
        for i in 0..TARGETS {
            wat.push_str(&format!("  )\n  (return (i32.const {}))\n", 1000 + i));
        }
        wat.push_str("  )\n  (i32.const 9999)\n))\n");

        let engine = WasmComponentEngine::new(None).unwrap();
        let module = engine.compile_module(wat.as_bytes()).unwrap();

        let mut store = wasmtime::Store::new(engine.engine(), ());
        store.set_fuel(1_000_000).unwrap();
        store.set_epoch_deadline(1);
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let dispatch = instance
            .get_typed_func::<i32, i32>(&mut store, "dispatch")
            .unwrap();

        for i in 0..TARGETS {
            let expected = i32::try_from(1000 + i).unwrap();
            let actual = dispatch
                .call(&mut store, i32::try_from(i).unwrap())
                .unwrap();
            assert_eq!(actual, expected, "br_table target mismatch at index {i}");
        }
        assert_eq!(
            dispatch
                .call(&mut store, i32::try_from(TARGETS).unwrap())
                .unwrap(),
            9999
        );
        assert_eq!(dispatch.call(&mut store, -1).unwrap(), 9999);
    }

    #[test]
    fn wasi_path_open_truncate_and_link_respect_readonly_perms() {
        // Regression coverage for wasmtime-wasi < 36.0.10 (GHSA-2r75-cxrj-cmph,
        // path_open(TRUNCATE) bypassing FilePerms::READ) and < 36.0.12
        // (hard link bypassing FilePerms when linking from a FilePerms::READ
        // preopen into a FilePerms::all() preopen). Both preopens grant
        // DirPerms::all() so directory permissions cannot mask FilePerms checks.
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let file_path = src_dir.path().join("readonly.txt");
        let original_contents = b"moltis-immutable-data";
        std::fs::write(&file_path, original_contents).unwrap();

        // WASI preview1 errno::PERM = 63 (ErrorCode::NotPermitted).
        const WASI_ERRNO_PERM: i32 = 63;

        let wat = r#"
(module
  (import "wasi_snapshot_preview1" "path_open"
    (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_link"
    (func $path_link (param i32 i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read"
    (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close"
    (func $fd_close (param i32) (result i32)))
  (memory (export "memory") 1)
  ;; "readonly.txt" at offset 0 (len 12)
  (data (i32.const 0) "readonly.txt")
  ;; "linked.txt" at offset 32 (len 10)
  (data (i32.const 32) "linked.txt")

  ;; Attempt path_open(OFLAGS_TRUNC=8) on preopen fd 3 (DirPerms::all, FilePerms::READ).
  (func (export "try_truncate") (result i32)
    (call $path_open
      (i32.const 3)    ;; src preopen dir fd (DirPerms::all, FilePerms::READ)
      (i32.const 0)    ;; dirflags
      (i32.const 0)    ;; path ptr ("readonly.txt")
      (i32.const 12)   ;; path len
      (i32.const 8)    ;; oflags = OFLAGS_TRUNC
      (i64.const 2)    ;; fs_rights_base = RIGHT_FD_READ
      (i64.const 0)    ;; fs_rights_inheriting
      (i32.const 0)    ;; fdflags
      (i32.const 64))) ;; opened_fd out ptr

  ;; Attempt path_link from fd 3 (DirPerms::all, FilePerms::READ) into
  ;; fd 4 (DirPerms::all, FilePerms::all) -> must fail with EPERM.
  (func (export "try_hard_link") (result i32)
    (call $path_link
      (i32.const 3)    ;; old_fd (DirPerms::all, FilePerms::READ)
      (i32.const 0)    ;; old_flags
      (i32.const 0)    ;; old_path ("readonly.txt")
      (i32.const 12)   ;; old_path_len
      (i32.const 4)    ;; new_fd (DirPerms::all, FilePerms::all)
      (i32.const 32)   ;; new_path ("linked.txt")
      (i32.const 10))) ;; new_path_len

  ;; Non-regression: normal read-only open + fd_read on fd 3 succeeds.
  (func (export "try_read") (result i32)
    (local $err i32)
    (local $fd i32)
    (local.set $err
      (call $path_open
        (i32.const 3)
        (i32.const 0)
        (i32.const 0)
        (i32.const 12)
        (i32.const 0)   ;; oflags = 0 (no truncate)
        (i64.const 2)   ;; RIGHT_FD_READ
        (i64.const 0)
        (i32.const 0)
        (i32.const 64)))
    (if (i32.ne (local.get $err) (i32.const 0))
      (then (return (i32.sub (i32.const 0) (local.get $err)))))
    (local.set $fd (i32.load (i32.const 64)))
    ;; iovec at 128: buf=256, len=64
    (i32.store (i32.const 128) (i32.const 256))
    (i32.store (i32.const 132) (i32.const 64))
    (local.set $err
      (call $fd_read (local.get $fd) (i32.const 128) (i32.const 1) (i32.const 136)))
    (drop (call $fd_close (local.get $fd)))
    (if (i32.ne (local.get $err) (i32.const 0))
      (then (return (i32.sub (i32.const 0) (local.get $err)))))
    (i32.load (i32.const 136)))
)
"#;

        let engine = WasmComponentEngine::new(None).unwrap();
        let module = engine.compile_module(wat.as_bytes()).unwrap();

        let mut wasi_builder = wasmtime_wasi::WasiCtxBuilder::new();
        // fd 3: mutable directory, read-only files.
        wasi_builder
            .preopened_dir(
                src_dir.path(),
                "src",
                wasmtime_wasi::DirPerms::all(),
                wasmtime_wasi::FilePerms::READ,
            )
            .unwrap();
        // fd 4: mutable directory, read-write files.
        wasi_builder
            .preopened_dir(
                dst_dir.path(),
                "dst",
                wasmtime_wasi::DirPerms::all(),
                wasmtime_wasi::FilePerms::all(),
            )
            .unwrap();
        let wasi_p1 = wasi_builder.build_p1();

        let mut store = wasmtime::Store::new(engine.engine(), wasi_p1);
        store.set_fuel(1_000_000).unwrap();
        store.set_epoch_deadline(1);
        let mut linker = wasmtime::Linker::new(engine.engine());
        wasmtime_wasi::preview1::add_to_linker_sync(&mut linker, |ctx| ctx).unwrap();
        let instance = linker.instantiate(&mut store, &module).unwrap();

        let try_truncate = instance
            .get_typed_func::<(), i32>(&mut store, "try_truncate")
            .unwrap();
        let trunc_errno = try_truncate.call(&mut store, ()).unwrap();
        assert_eq!(
            trunc_errno, WASI_ERRNO_PERM,
            "path_open(TRUNCATE) must fail with EPERM on FilePerms::READ even with DirPerms::all()"
        );
        assert_eq!(
            std::fs::read(&file_path).unwrap(),
            original_contents,
            "file contents must remain intact after rejected TRUNCATE"
        );

        let try_hard_link = instance
            .get_typed_func::<(), i32>(&mut store, "try_hard_link")
            .unwrap();
        let link_errno = try_hard_link.call(&mut store, ()).unwrap();
        assert_eq!(
            link_errno, WASI_ERRNO_PERM,
            "path_link must fail with EPERM when source and destination FilePerms differ"
        );
        assert!(!dst_dir.path().join("linked.txt").exists());

        let try_read = instance
            .get_typed_func::<(), i32>(&mut store, "try_read")
            .unwrap();
        let bytes_read = try_read.call(&mut store, ()).unwrap();
        assert_eq!(
            bytes_read,
            i32::try_from(original_contents.len()).unwrap(),
            "legitimate read-only open and read must still succeed"
        );
    }
}
