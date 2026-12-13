import { t } from "../i18n";
import { errorText, h } from "../ui";

/** Set by the global search or a link: document and section to show. */
let pending: { doc: string; anchor?: string } | null = null;

export function openDocs(doc: string, anchor?: string) {
  pending = { doc, anchor };
  if (location.hash === "#/docs") window.dispatchEvent(new HashChangeEvent("hashchange"));
  else location.hash = "#/docs";
}

// Both the renderer and the documents are bundled locally.
export function mount(root: HTMLElement) {
  const target = pending;
  pending = null;
  let disposed = false;
  let cleanup: (() => void) | undefined;
  const loading = h("p", { role: "status" }, t("common.loading"));
  root.append(loading);
  void import("./docs").then((docs) => {
    if (disposed) return;
    loading.remove();
    cleanup = docs.mount(root, target);
  }).catch((error) => {
    if (!disposed) root.replaceChildren(h("p", { role: "alert" }, errorText(error)));
  });
  return () => {
    disposed = true;
    cleanup?.();
  };
}
