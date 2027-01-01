# Playground

A static page that runs the `domq-wasm` module in the browser: paste HTML, try
a selector, and see matches, the tree, text, Markdown, JSON and HTML.
Deployed to <https://iamsaquib8.github.io/domq/> on pushes to `main` by
[`pages.yml`](../.github/workflows/pages.yml). The deployed page shows the wasm
crate version and short commit so you can tell which build you are using.

The extraction tabs work on the whole document. Try **Blog article** in
**Reader** and use **Show in tree** to find the selected article. **Metadata**,
**Links** and **Resources** share an optional base URL for resolving relative
paths. The playground displays these URLs as text. **Chunks** lets you set
the Markdown character budget. **Tables** previews up to 5,000 cells
in a worker. **Copy CSV** exports all rows as raw CSV. In a spreadsheet, import
the values as text to preserve the original cell contents.
The example link includes the base URL and character budget.

## Run it locally

The page imports the wasm build from `playground/pkg/`, which is not checked in.
It uses the full `extract` build (the crate's default features), the same
module as `domq-wasm/extract` on npm, so reader mode, metadata, chunks and the
rest of the extraction API are available to it. The npm package's core build
(`domq-wasm`) is smaller and leaves extraction out; see
[`wasm/README.md`](../wasm/README.md).

```sh
cd wasm
wasm-pack build --target web --release --no-pack --out-dir ../playground/pkg
cd ..
python3 -m http.server -d playground 8000   # then open http://localhost:8000
```

To run the browser smoke test after building, serve the repository root with
`python3 -m http.server 8001 --bind 127.0.0.1` and open
<http://127.0.0.1:8001/tests/playground.html>. It loads the playground in a
frame and checks the six extraction tabs against a small document.

Files: `index.html` (markup), `app.js` (wiring), `presets.js` (example inputs),
`style.css`, `favicon.svg`.
