# Allocator

This crate provides `assign_global!()` and re-exports `MiMalloc` from Microsoft's
[mimalloc Rust bindings](https://github.com/microsoft/mimalloc/tree/dev3/contrib/rust).
The version is set in the [workspace manifest](../../Cargo.toml).
WASM targets retain Rust's default allocator and do not depend on mimalloc.

The Python crate enables `local_dynamic_tls`, which forwards the upstream feature.
Cargo can unify this feature when building Python and other consumers together.

The [Cargo configuration](../../.cargo/config.toml) defaults `MIMALLOC_DEFINES` to
`MI_PROFILE=0`, disabling built-in profiling. An existing environment value takes
precedence.
