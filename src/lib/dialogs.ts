// The system's file windows, one at a time. While one is open it keeps one of
// the backend's few worker threads waiting, and on Linux it doesn't keep you
// from using Arbor: opening a few of them would leave no thread for anything
// else, and Arbor would stand still until they were closed.

import { open, save, type OpenDialogOptions, type SaveDialogOptions } from "@tauri-apps/plugin-dialog";
import { toasts } from "./ui.svelte";

let showing = false;

/** What was chosen; null when nothing was, or another window is still open. */
async function one<T>(show: () => Promise<T | null>): Promise<T | null> {
  if (showing) {
    toasts.push("info", "Another file window is still open. Close that one first.");
    return null;
  }
  showing = true;
  try {
    return await show();
  } catch (e) {
    toasts.push("error", `Couldn't open the file window: ${e}`);
    return null;
  } finally {
    showing = false;
  }
}

/** Choose a file or, with `directory`, a folder (several with `multiple`). */
export const pickPath = <T extends OpenDialogOptions>(options: T) => one(() => open(options));
/** Choose where to save a file. */
export const pickSaveFile = (options: SaveDialogOptions) => one(() => save(options));
