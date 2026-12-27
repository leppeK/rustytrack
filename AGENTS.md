# Contributor / agent guide

Read `PLAN.md` for the architecture. Hard rules:

1. **Contracts live in `crates/rt-core`.** Do not change `rt-core` in a feature
   task; if you need a change, stop and describe it in your report.
2. **Units & signs:** degrees, centimetres; conventions documented in
   `crates/rt-core/src/lib.rs`. Camera space uses OpenCV axes (X right, Y down, Z forward).
3. **Hot path:** no heap allocation per frame/pose after warm-up. Pre-allocate.
4. **Your crate only:** each task owns one directory under `crates/`. Do not edit
   the root `Cargo.toml` (members use the `crates/*` glob) or other crates.
   Add deps with `cargo add -p <crate> <dep>`.
5. **Crate manifest template:** use `version.workspace = true`, `edition.workspace = true`,
   `license.workspace = true`, `repository.workspace = true`, `rust-version.workspace = true`,
   `[lints] workspace = true`, and `rt-core.workspace = true` for the core dep.
6. **Platform code** behind `#[cfg(target_os = "linux")]` / `"windows"`; the
   workspace must still build on both (stub with `Error::Unsupported`).
7. **Quality gate (must pass before reporting done):**
   ```sh
   nix shell nixpkgs#rustfmt nixpkgs#clippy -c sh -c \
     'cargo fmt -p <crate> && cargo clippy -p <crate> --all-targets -- -D warnings && cargo test -p <crate>'
   ```
8. Tests: unit tests in-module; deterministic (seeded RNG); no hardware needed.
   Hardware-only paths get `#[ignore]` tests.
9. No `unsafe` unless required for FFI/OS APIs; every `unsafe` block gets a `// SAFETY:` comment.
10. Do not run `git commit`; the lead integrates.
11. Other agents work in parallel in sibling crates. Create your crate with
    `cargo new --lib crates/<name> --vcs none` and immediately fix its manifest so
    the workspace never has a broken `Cargo.toml`. Ignore build errors in crates you don't own.
12. Final report: public API summary, test list, any deviations / open issues (brief).
