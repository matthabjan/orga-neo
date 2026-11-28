import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const base = readFileSync(new URL("./base.css", import.meta.url), "utf8");
const styles = readFileSync(new URL("./styles.css", import.meta.url), "utf8");

/** The value of a colour token, e.g. token(base, "--line-input"). */
function token(css: string, name: string): string {
  const m = css.match(new RegExp(`${name}\\s*:\\s*(#[0-9A-Fa-f]{6}|#[0-9A-Fa-f]{3})\\b`));
  if (!m) throw new Error(`no ${name}`);
  return m[1];
}
function lum(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a: string, b: string): number {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

describe("fields to type in", () => {
  it("have borders of at least 3:1 on every background they sit on", () => {
    const line = token(base, "--line-input");
    for (const bg of ["#FFFFFF", token(base, "--page"), token(styles, "--paper")]) expect(contrast(line, bg)).toBeGreaterThanOrEqual(3);
  });

  it("stay black in the high-contrast scheme", () => {
    const kontrast = styles.slice(styles.indexOf(':root[data-scheme="kontrast"] {'));
    expect(token(kontrast, "--line-input")).toBe("#000");
  });
});

describe("the focus ring", () => {
  it("has a dark inner line, as the yellow alone is too faint on white", () => {
    expect(contrast(token(base, "--focus"), "#FFFFFF")).toBeLessThan(3);
    expect(base).toMatch(/:focus-visible\{[^}]*box-shadow:0 0 0 2px var\(--ink\)/);
    expect(contrast(token(base, "--ink"), "#FFFFFF")).toBeGreaterThanOrEqual(3);
  });
});
