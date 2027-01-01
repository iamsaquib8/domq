# Working in this repository

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) for the rules, load-bearing principles,
scope, toolchain, and verification commands, and
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for how the crate is structured.
`CONTRIBUTING.md` is the single source of truth — do not duplicate rules here.

Common commands:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo test --workspace --all-features
cargo test --no-default-features --features json
python3 scripts/changelog.py check
```

For user-visible changes, add a fragment under `changes/` (see
[`changes/README.md`](changes/README.md)) instead of editing `CHANGELOG.md`.
