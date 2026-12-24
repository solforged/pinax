import { isTauri } from "@tauri-apps/api/core";
import { api } from "./api";
import { escapeHtml } from "./markdown";
import type { Block } from "./types";

/** Draws the picture of a figure. `source` is the hash of the file its version came from, which
 * lets the browser keep the picture for as long as the version has that text. */
export function renderPicture(
  version: { work_id: string; edition_id: string },
  block: Block,
  source?: string,
): string {
  const path = [version.work_id, version.edition_id, ...block.asset_ref!.split("/")];
  const query = source ? `?v=${source.slice(0, 16)}` : "";
  const address = escapeHtml(`/api/v1/assets/${path.map(encodeURIComponent).join("/")}${query}`);
  const from = isTauri() ? `data-picture="${address}"` : `src="${address}"`;
  return `<img class="picture" ${from} alt="${escapeHtml(block.alt ?? "Picture")}" />`;
}

/** Fetches the pictures under `root` in the app, where no address leads to them. */
export function loadPictures(root: HTMLElement): void {
  for (const img of root.querySelectorAll<HTMLImageElement>("img[data-picture]")) {
    api.getPicture(img.dataset.picture!).then(
      (address) => (img.src = address),
      () => (img.src = "data:,"), // Shows the words in its place, as a browser does.
    );
  }
}
