// Keep keyboard focus across a full redraw (root.innerHTML is replaced on
// every render, which would otherwise drop focus to the page).

/** Where focus was, said in terms that survive a redraw. */
export interface FocusMark {
  /** Selector for the same element in the new page. */
  exact: string;
  /** Selector for its kind (same data-act), with its position, for when it is gone. */
  kind: string;
  index: number;
}

export function markFocus(root: HTMLElement): FocusMark | null {
  const el = document.activeElement;
  if (!(el instanceof HTMLElement) || el === root || !root.contains(el)) return null;
  if (el.id) return { exact: `#${CSS.escape(el.id)}`, kind: "", index: 0 };
  const act = el.dataset.act;
  if (!act) return null;
  const kind = `[data-act="${CSS.escape(act)}"]`;
  // All data-* attributes: buttons of one kind differ by item (data-id,
  // data-day, data-view) or direction (data-by on the month arrows).
  let exact = "";
  for (const a of el.attributes) if (a.name.startsWith("data-")) exact += `[${a.name}="${CSS.escape(a.value)}"]`;
  let index = 0;
  try {
    index = [...root.querySelectorAll(kind)].indexOf(el);
  } catch {
    /* see restoreFocus */
  }
  return { exact, kind, index };
}

/** The opening tag of the element marked autofocus: tells whether a redraw brought a new one. */
export function autofocusTag(root: HTMLElement): string {
  const html = root.querySelector("[autofocus]")?.outerHTML ?? "";
  return html.slice(0, html.indexOf(">") + 1);
}

/**
 * Focus the marked element in the redrawn page, or, when it is gone (e.g.
 * deleted), the one of its kind that took its place. Returns false when
 * nothing fitting was found.
 */
export function restoreFocus(root: HTMLElement, mark: FocusMark | null): boolean {
  if (!mark) return false;
  let el: HTMLElement | null = null;
  try {
    el = root.querySelector<HTMLElement>(mark.exact);
    if (!el && mark.kind) {
      const all = root.querySelectorAll<HTMLElement>(mark.kind);
      el = all[Math.min(mark.index, all.length - 1)] ?? null;
    }
  } catch {
    // a selector the engine does not take: losing focus is the old behaviour, not a reason to fail the redraw
  }
  if (!el) return false;
  el.focus({ preventScroll: true });
  return document.activeElement === el;
}
