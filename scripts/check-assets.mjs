// After `vite build`: every .js and .css file in dist/assets must start with
// ASSET_HEAD, so Tauri's content sniffing cannot take it for something else
// (0.5.0 shipped a stylesheet that Tauri served as a tar archive). Part of
// `npm run build`, which `tauri build` runs, so a release cannot skip it.

import { readdirSync, readFileSync } from "node:fs";
import { ASSET_HEAD } from "./asset-head.mjs";

const dir = new URL("../dist/assets/", import.meta.url);
const files = readdirSync(dir).filter((f) => f.endsWith(".js") || f.endsWith(".css"));
const bad = files.filter((f) => !readFileSync(new URL(f, dir), "latin1").startsWith(ASSET_HEAD));

if (!files.length) {
  console.error("✗ No .js or .css files in dist/assets.");
  process.exit(1);
}
if (ASSET_HEAD.length < 262 || /ustar/.test(ASSET_HEAD)) {
  console.error("✗ ASSET_HEAD must be at least 262 bytes and must not contain a file signature.");
  process.exit(1);
}
if (bad.length) {
  console.error(`✗ Without the fixed head (Tauri may serve them with a wrong type): ${bad.join(", ")}`);
  process.exit(1);
}
console.log(`✓ ${files.length} .js/.css files start with the fixed head.`);
