//! WASM plugin runtime — sandboxed execution of third-party plugins.
//!
//! WASM plugins implement a well-defined ABI (host functions + guest exports).
//! The WasmPlugin struct wraps a compiled WASM module and implements the
//! Plugin trait, making WASM plugins indistinguishable from native plugins
//! to the pipeline.
//!
//! ## ABI Contract (Guest exports)
//!
//! ```text
//! iongate_plugin_name()    -> ptr, len    // returns plugin name
//! iongate_on_access()      -> i32         // 0=continue, 1=skip, negative=error
//! iongate_on_pre_route()   -> i32
//! iongate_on_pre_proxy()   -> i32
//! iongate_on_post_proxy()  -> i32
//! iongate_on_response()    -> ptr, len    // returns modified body
//! iongate_on_log()         -> void
//! ```
//!
//! ## Host functions (provided to guest)
//!
//! ```text
//! iongate_ctx_get(key_ptr, key_len) -> ptr, len    // read context value
//! iongate_ctx_set(key_ptr, key_len, val_ptr, val_len) // write context value
//! iongate_header_get(key_ptr, key_len) -> ptr, len
//! iongate_header_set(key_ptr, key_len, val_ptr, val_len)
//! iongate_log(level, msg_ptr, msg_len)
//! ```

// TODO: Implement WasmPlugin struct backed by wasmtime
// This will be implemented in the next iteration.
// The Plugin trait and Pipeline are ready to accept WasmPlugin instances.
