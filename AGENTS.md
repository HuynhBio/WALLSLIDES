# WallSlides Hard Rules
- NEVER add any crate to `Cargo.toml` (`[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`).
- NEVER use `core::fmt` (`format!`, `println!`, `eprintln!`) in runtime code; use stack byte buffers.
- Keep `panic = "abort"` and size flags strictly in `[profile.release]`; do not commit `-Z` flags to `.cargo/config.toml`.

