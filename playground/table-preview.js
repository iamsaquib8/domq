// Spans expand during extraction. Keep that work off the main thread and
// send back only the part of the tables that fits in the preview.
import init, { Document } from "./pkg/domq_wasm.js";

self.onmessage = async ({ data: { html, maxTables, maxCells } }) => {
  let doc;
  try {
    await init();
    doc = new Document(html);
    const tables = doc.tables();
    const preview = [];
    let remaining = maxCells;
    let more = false;
    for (const rows of tables) {
      if (preview.length === maxTables || !remaining) {
        more = true;
        break;
      }
      const cells = [];
      preview.push({ rows: rows.length, cells });
      for (const row of rows) {
        // A short first row says nothing about the width of later rows.
        if (row.length > remaining || !remaining) {
          if (remaining) cells.push(row.slice(0, remaining));
          more = true;
          break;
        }
        cells.push(row);
        remaining -= Math.max(1, row.length); // empty rows also create a DOM node
      }
      if (more) break;
    }
    self.postMessage({ count: tables.length, hasRows: tables.some((t) => t.length), preview, more });
  } catch {
    self.postMessage(null);
  } finally {
    doc?.free();
  }
};
