//! The fixture plugin as a WebAssembly component (`wasm32-wasip2`). Empty on
//! native targets.
#![cfg(target_arch = "wasm32")]

helmsmith_plugin_sdk::export_wasm_plugin!(helmsmith_plugin_fixture::Fixture);
