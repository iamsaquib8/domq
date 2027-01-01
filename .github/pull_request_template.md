<!-- Thanks for contributing! See CONTRIBUTING.md. -->

**What & why**


**Checklist**
- [ ] `cargo fmt --all -- --check`, `cargo clippy --workspace --all-features --all-targets -- -D warnings` clean
- [ ] `cargo test --workspace --all-features` passes (plus `cargo test --no-default-features --features json` and `cargo test -p domq-derive`)
- [ ] Added a test for the changed behaviour
- [ ] No new default dependencies; no `unwrap`/`expect`/`panic`/indexing on input-derived data
- [ ] Bindings parity updated if public API changed (`wasm/`, `python/`, `.d.ts` and `.pyi` stubs), and `wasm` gzipped size gates still pass
- [ ] Guide (`book/`) and `python3 book/check-api.py` updated if CLI help or public API changed
- [ ] Conformance/reader-mode reports regenerated if parsing or reader mode changed (`docs/conformance.md`, `docs/reader-mode.md`)
- [ ] A changelog fragment in `changes/` (for user-visible changes; see `changes/README.md`), not an edit to `CHANGELOG.md`
