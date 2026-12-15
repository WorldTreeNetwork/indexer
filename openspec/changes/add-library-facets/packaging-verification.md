# Package verification

`cargo package -p library-format --allow-dirty --offline` built and verified the crate locally; nothing was published. Archive inspection confirmed package-level license-file=LICENSE, no misleading MIT-only package expression, unmodified source JSON and its recorded SHA-256, full upstream LGPL text, REUSE attribution, provenance, transformation notes, MIT Rust license and self-contained feed test fixture. Workspace Cargo.toml license remains MIT. The source JSON hash is 0e9c25b3860cec74ce9367b0434c538caac4a3128a4c91c5fc7824fdc648d479.
