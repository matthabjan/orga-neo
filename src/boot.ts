// What the app shows at start, decided from the backend alone (no page, no
// global state), so the start-up path can be tested.

import type { Backend, Status } from "./backend";
import { OpenData, normalizeOpen } from "./model";
import { errorText } from "./state";

export type StartView = "missing" | "loadfail" | "setup" | "home";

/**
 * - a chosen data folder that is missing: "missing", never the setup (that
 *   would start a second, empty vault);
 * - open.json unreadable: "loadfail", never the empty stand-in (the next save
 *   would overwrite the file);
 * - else "setup" or "home" with the loaded data.
 * A vault left open by a reload is closed again: the UI starts locked.
 */
export async function startState(backend: Backend, status: Status): Promise<{ view: StartView; data?: OpenData }> {
  if (status.dataDirMissing) return { view: "missing" };
  let data: OpenData | undefined;
  try {
    data = normalizeOpen(JSON.parse((await backend.loadOpen()) || "null"));
  } catch (e) {
    // Only the kind of failure is logged, never the file's content.
    backend.logError(`open.json could not be read: ${e instanceof SyntaxError ? "not valid JSON" : e instanceof Error ? e.name : errorText(e)}`);
  }
  if (status.unlocked) await backend.vaultLock();
  if (!data) return { view: "loadfail" };
  return { view: status.initialized ? "home" : "setup", data };
}
