import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { defineConfig, type Plugin } from "vite";
import { ASSET_HEAD } from "./scripts/asset-head.mjs";

/**
 * Put ASSET_HEAD in front of every built .js and .css file.
 *
 * The desktop app serves these files through Tauri, which guesses their type
 * from the first bytes (the `infer` crate) before it looks at the extension.
 * Version 0.5.0 broke because its stylesheet happened to carry the letters
 * "ustar" (in "--mustard") at byte 257, where tar archives keep their
 * signature: Tauri sent it as application/x-tar and the window showed no
 * styles at all. With this fixed head, the bytes any signature looks at are
 * always our own comment. scripts/check-assets.mjs checks the result after
 * every build.
 */
function assetHead(): Plugin {
  let outDir = "";
  return {
    name: "orga-neo-asset-head",
    apply: "build",
    configResolved(config) {
      outDir = resolve(config.root, config.build.outDir, config.build.assetsDir);
    },
    // On the written files, after every other plugin (Vite still rewrites
    // chunks with lazy imports in generateBundle).
    closeBundle() {
      for (const name of readdirSync(outDir)) {
        if (!name.endsWith(".js") && !name.endsWith(".css")) continue;
        const path = join(outDir, name);
        const text = readFileSync(path, "utf8");
        if (!text.startsWith(ASSET_HEAD)) writeFileSync(path, ASSET_HEAD + text);
      }
    },
  };
}

export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { target: "es2022", outDir: "dist" },
  plugins: [assetHead()],
});
