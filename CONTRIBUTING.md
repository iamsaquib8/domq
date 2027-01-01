# Contributing

Thanks for your interest! This is a small, focused crate — contributions that
keep it small and focused are very welcome.

## Two load-bearing principles

1. **Never panic on input.** `parse` must always return a best-effort tree for
   *any* byte sequence. No `unwrap`/`expect`/`panic`/indexing on input-derived
   data — the lib denies those clippy lints. Use `get(..)` and iterators. New
   code should be exercised by the proptest suite and ideally the fuzz harness.
2. **Stay tiny and zero-dependency by default.** The default build has no
   external runtime dependencies. New dependencies must be optional, behind a
   feature, and justified. Prefer hand-rolled, `no_std`-friendly code.

## Scope

This is intentionally a *forgiving* parser, not a WHATWG-compliant one. Proposals
to add the full tree-construction algorithm (adoption agency, foster parenting,
auto `<html>`/`<head>`/`<body>`) are out of scope — that's what `html5ever` is
for. Bug fixes, more entity coverage, more implicit-close cases, performance, and
ergonomics are all in scope.

## Toolchain and formatting

- **Development toolchain:** current Rust `stable` (edition 2024).
- **MSRV:** Rust **1.88**, enforced by the CI `msrv` job. There is
  intentionally no `rust-toolchain.toml`, so local `stable` development and the
  CI `1.88.0` / `beta` / `nightly` jobs do not fight each other.
- **Formatting:** default `rustfmt` settings (no `rustfmt.toml` needed) and
  [`.editorconfig`](.editorconfig) for UTF-8, LF, trailing newlines, and
  indentation across Rust, Python, YAML, JSON, TOML, JS, and Markdown.

## Development

### Rust library, derive macro, and CLI

```sh
cargo test --workspace --all-features    # unit + corpus snapshots + proptest + doctests
cargo test                               # default features
cargo test --no-default-features --features json
cargo test --features derive             # #[derive(FromHtml)] end-to-end tests
cargo test -p domq-derive                # macro compile-fail (trybuild) tests
cargo test -p domq-cli                   # CLI + MCP tests
cargo run -p domq-cli -- --help

cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo fmt --all -- --check

# Zero runtime dependencies (default features)
test "$(cargo tree -p domq -e normal --prefix none | sort -u | wc -l)" -eq 1

# no_std (bare-metal alloc only) and MSRV checks
cargo build --no-default-features --features json,query,markdown --target thumbv7em-none-eabi
cargo +1.88.0 check --no-default-features --features json,serde,query,markdown,std,derive
cargo +1.88.0 check -p domq-cli
```

Snapshot tests use [`insta`]: after an intentional output change, run
`INSTA_UPDATE=always cargo test --test corpus` and review the diff before
committing the updated `.snap` files. After changing a `domq-derive` diagnostic,
run `TRYBUILD=overwrite cargo test -p domq-derive` and review the `.stderr`
diff.

[`insta`]: https://insta.rs/

### JavaScript / WASM (`wasm/`)

```sh
cd wasm
cargo fmt --check
for features in "" "--no-default-features"; do
  cargo clippy --target wasm32-unknown-unknown --release $features -- -D warnings
  cargo clippy --target wasm32-unknown-unknown --tests $features -- -D warnings
done
node npm/build.mjs                              # core -> pkg/, extract -> pkg/extract/
wasm-pack test --node                           # extract build
wasm-pack test --node -- --no-default-features  # core build
sh npm/smoke-test.sh                            # pack and test both entries in Node
gzip -9 -c pkg/domq_wasm_bg.wasm | wc -c        # CI gate: < 60,000 bytes
gzip -9 -c pkg/extract/domq_wasm_bg.wasm | wc -c # CI gate: < 81,000 bytes
```

### Python (`python/`)

```sh
python3 -m pip install maturin pytest mypy
maturin develop --manifest-path python/Cargo.toml
python3 -m pytest -q python/tests
python3 -m mypy.stubtest domq
```

### Playground (`playground/`)

After building the wasm package into `playground/pkg` (see
[`playground/README.md`](playground/README.md)):

```sh
python3 -m http.server -d playground 8000
```

### Guide / book (`book/`)

When changing CLI help text, Rust examples, or JavaScript/Python public APIs:

```sh
sh book/gen-cli.sh                              # regenerate book/src/cli.md from --help
rm -rf target/book
CARGO_TARGET_DIR=target/book cargo build --lib
LIB_DIR=$(dirname "$(find target/book/debug -name 'libdomq-*.rlib' | head -n 1)")
mdbook test book -L "$LIB_DIR"
mdbook build book
python3 book/check-api.py                       # requires wasm/pkg .d.ts from npm/build.mjs
```

### Conformance and reader-mode reports (`conformance/`)

CI checks that generated reports match the current parser and reader mode:

```sh
sh conformance/fetch.sh                         # pinned WPT, Readability, AEB, WCXB (~230 MB)
cargo fmt --manifest-path conformance/Cargo.toml -- --check
cargo clippy --manifest-path conformance/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path conformance/Cargo.toml
cargo run --release --manifest-path conformance/Cargo.toml -- --check docs/conformance.md
cargo run --release --manifest-path conformance/Cargo.toml --bin quality -- --check docs/reader-mode.md
```

Pass `--write` instead of `--check` after an intentional change and review the
diff.

### Benchmarks and fuzzing

```sh
cd benchmarks && cargo bench
cd benchmarks && cargo run --release --example memory
cargo test --features simd

cargo +nightly fuzz run parse
cargo +nightly fuzz run select
cargo +nightly fuzz run markdown
cargo +nightly fuzz run differential            # our tree vs html5ever on the claimed subset
```

### Changelog fragments

```sh
python3 -m unittest discover -s scripts -p 'test_changelog.py'
python3 scripts/changelog.py check
```

## How the code is built and reviewed

The maintainers use AI coding assistants while building this project, and
contributors may too. The standard is the same regardless of who (or what)
wrote the patch:

- A human contributor understands the change and can explain why it is right.
- It follows the two load-bearing principles above (never panic on input, zero
  default runtime dependencies) and stays within the forgiving-parser scope.
- It includes tests for the changed behaviour, and passes `cargo fmt`,
  `cargo clippy`, and the relevant checks above.
- Changes that affect parsing or reader mode are reviewed against the
  conformance report (`docs/conformance.md`), the reader-mode benchmark report
  (`docs/reader-mode.md`), property tests, and fuzz smoke runs in CI.

## Before opening a PR

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-features --all-targets -- -D warnings`, and the relevant test suites pass.
- Add a test for the behaviour you changed (a corpus fixture is great for
  parsing changes).
- Keep the MSRV at 1.88 (edition 2024); the CI `msrv` job enforces it. Raise it
  only in a minor release, and never to a Rust release less than about six
  months old.
- Keep `wasm`, `python`, `.d.ts`/`.pyi` stubs, `book/`, and `conformance/`
  reports in sync when your change touches them.
- For anything user-visible, add a changelog fragment, `changes/<slug>.<kind>.md`
  (see [changes/README.md](changes/README.md)); do not edit `CHANGELOG.md`, so
  pull requests don't conflict with each other.
