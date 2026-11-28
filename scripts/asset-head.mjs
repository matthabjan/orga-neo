// The comment every built .js and .css file starts with (see vite.config.ts).
// Plain ASCII, longer than the 262 bytes that content sniffing inspects (tar
// looks at bytes 257-261), and without any file signature in it.

const text = "Orga-Neo. This comment keeps the first bytes of the file fixed, so that the desktop app's content sniffing (Tauri, infer crate) always serves it as JavaScript or CSS and never mistakes it for an archive or another binary type.";

export const ASSET_HEAD = `/* ${text.padEnd(300, " ")} */\n`;
