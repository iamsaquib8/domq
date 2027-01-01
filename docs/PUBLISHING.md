# Publishing & release runbook

The library and derive crates, the CLI crate and its prebuilt binaries, the
WASM/npm package, the Python package, Homebrew and docs.rs. Run from a clean
`main` with green CI. Keep all versions in lock-step:

- `version` in `Cargo.toml`, `derive/Cargo.toml`, `cli/Cargo.toml`,
  `wasm/Cargo.toml` and `python/Cargo.toml` (npm and PyPI take theirs from the
  last two);
- the `domq-derive` requirement in `Cargo.toml` and the `domq` requirement in
  `cli/Cargo.toml` and `python/Cargo.toml`;
- `domq = "X.Y"` and `domq-wasm@X.Y` in `README.md`, `derive/README.md`,
  `derive/src/lib.rs`, `wasm/README.md`, `book/src/install.md` and
  `book/src/cookbook/{extracting,lint}.md`, and the supported versions in
  `SECURITY.md`.

`grep -rn 'X.Y' --include='*.toml' --include='*.md' .` with the old version
finds anything missed.

## 0. Pre-flight

```sh
cargo test --workspace --all-features
cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo fmt --all -- --check
cargo +1.88.0 check --no-default-features --features json,serde,query,markdown,std,derive  # MSRV
cargo doc --no-deps --all-features                                      # docs build
cargo publish --dry-run                                                 # packaging
```

Bump the versions (above), run `python3 scripts/changelog.py release X.Y.Z` to
turn the `changes/` fragments into the new `CHANGELOG.md` section (then add the
summary and upgrade notes), and update ROADMAP's "Where we are", "What works where" and
"Shipped". Merge that, then tag `main`:

```sh
git tag v0.7.0 && git push origin main --tags
```

## 1. crates.io

```sh
cargo login                  # paste a token from https://crates.io/me
cargo publish -p domq-derive # the derive macro first (the library's `derive` feature needs it)…
cargo publish -p domq        # …then the library…
cargo publish -p domq-cli    # …then the CLI, which depends on it
```

Pushing the `v*` tag runs `.github/workflows/release.yml`, which attaches
prebuilt `domq` binaries and `SHA256SUMS` to the GitHub release (and
`cargo binstall domq-cli` picks them up).

docs.rs builds automatically from the published crate (config is already in
`Cargo.toml` under `[package.metadata.docs.rs]`, building all features).

## 2. npm (WASM bindings)

**Automated:** pushing a `v*` tag runs the `npm` job in
`.github/workflows/release.yml`, which builds, smoke-tests and publishes with
npm *trusted publishing* (OIDC, with provenance) — no token in the repo. One-time
setup: npmjs.com → `domq-wasm` → Settings → Trusted publishing → GitHub
Actions, repository `iamsaquib8/domq`, workflow `release.yml`,
environment `npm`. The manual steps below are the fallback.

The npm version comes from `wasm/Cargo.toml`; bump it there. The package is
one `--target web` build per entry plus a small Node entry point
(`npm/node.js`) and an `"exports"` map. Two builds from one crate (the
`extract` cargo feature, on by default):

- `domq-wasm`: the **core** (`--no-default-features`), in the package root;
- `domq-wasm/extract`: the **full** build with extraction (`mainContent`,
  `metadata`, `links`, `resources`, `toMarkdownChunks`, `tables`, `toCsv`),
  in `extract/`.

`npm/build.mjs` runs both `wasm-pack build`s and then `npm/finish.mjs`, which
adds each entry's Node entry point, the `"exports"` map and the `files` list,
and checks that the core's `.d.ts` declares none of the extraction API. Don't
build with `--target nodejs` or `bundler`: the one package serves every runtime.

```sh
cd wasm
node npm/build.mjs                              # core -> pkg/, extract -> pkg/extract/, Node entry points, "exports"
wasm-pack test --node                           # binding tests, extract build
wasm-pack test --node -- --no-default-features  # binding tests, core build
sh npm/smoke-test.sh                            # npm-pack pkg/, install it, run tests/node.mjs against both entries
gzip -9 -c pkg/domq_wasm_bg.wasm | wc -c            # core: expect ~56.6 KB (CI gate: 60000 bytes)
gzip -9 -c pkg/extract/domq_wasm_bg.wasm | wc -c    # extract: expect ~77.8 KB (CI gate: 80000 bytes)

cd pkg
npm pack --dry-run                              # expect 11 files: LICENSE, README.md, package.json, and per entry the .wasm, .js, .d.ts and node.js
npm login
npm publish --access public
```

The npm package is `domq-wasm`, like the crate. npm refuses plain `domq` as too
similar to an existing package (`dom-q`). Up to 0.3.0 it was published as
`dom-tree-wasm`, which is now deprecated in favour of `domq-wasm`.

The playground (<https://iamsaquib8.github.io/domq/>) redeploys by
itself on pushes to `main` that touch `src/`, `wasm/` or `playground/`
(`.github/workflows/pages.yml`). It needs a one-time setting: Settings → Pages
→ Build and deployment → Source: **GitHub Actions**.

## 3. PyPI

**Automated:** the same `v*` tag runs `.github/workflows/python.yml`, which
builds the abi3 wheels and the sdist and publishes them with trusted
publishing (environment `pypi`). The version comes from `python/Cargo.toml`.

## 4. Homebrew

The `release` job's summary prints a filled-in formula. Copy it into the tap
(see [packaging/homebrew/README.md](../packaging/homebrew/README.md)), commit
and push, then `brew update && brew upgrade iamsaquib8/tap/domq && domq --version`.

## 5. Post-publish

- Confirm <https://docs.rs/domq> built and <https://crates.io/crates/domq>
  shows the new version.
- Confirm <https://www.npmjs.com/package/domq-wasm> and
  <https://pypi.org/project/domq/> show it, and that
  <https://iamsaquib8.github.io/domq/docs/> (the guide) and
  <https://iamsaquib8.github.io/domq/> (the playground) load.
- Confirm the README badges render (CI / crates.io / npm / PyPI / docs.rs).
- Check that the GitHub repo About description and social preview image
  (`docs/assets/social-preview.png`) are current, and that Discussions are open
  for release feedback.
- Verify deprecated pre-0.4 package names point to `domq` / `domq-cli` /
  `domq-wasm` (`dom-tree-rs`, `domtree-cli`, `dom-tree-wasm`).
- Post release announcements outside the repository (drafts are kept privately,
  not checked into git).
