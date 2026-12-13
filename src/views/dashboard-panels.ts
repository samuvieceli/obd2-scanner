// Dashboard: saved panels (save, rename, edit, duplicate, delete) and their menu.
import { t } from "../i18n";
import { confirmedParameterKeys, state, vehicleParametersReady } from "../store";
import { button, h, pidMatches, pidPickerText, toast, toastAction } from "../ui";
import { PANEL_TITLE_MAX, duplicateNamedPanel, prefs, removeNamedPanel, restoreNamedPanel, saveNamedPanel, updateNamedPanel, type SavedPanel } from "../prefs";

export function openSavePanel(container: HTMLElement, keys: string[], saved: () => void) {
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const name = h("input", { type: "text", required: true, maxLength: PANEL_TITLE_MAX });
  const error = h("p", { role: "alert", class: "small", hidden: true });
  const dialog = h("dialog", { class: "card sheet", "aria-labelledby": "dashboard-panel-dialog-title" });
  const submit = (event: Event) => {
    event.preventDefault();
    try {
      const result = saveNamedPanel(name.value, keys);
      if (result === "saved") {
        dialog.close();
        saved();
        return;
      }
      error.textContent = t(result === "duplicate" ? "dashboard.savedPanels.duplicate" : "dashboard.savedPanels.invalid");
    } catch {
      error.textContent = t("dashboard.savedPanels.writeFailed");
    }
    error.hidden = false;
    name.focus();
  };
  dialog.append(h("form", { onsubmit: submit },
    h("h2", { id: "dashboard-panel-dialog-title" }, t("dashboard.savedPanels.save")),
    h("label", { class: "field mt" }, h("span", { class: "label" }, t("dashboard.savedPanels.name")), name),
    h("p", { class: "muted small" }, t("dashboard.savedPanels.count", { n: keys.length })),
    error,
    h("div", { class: "row wrap mt" },
      h("button", { type: "submit", class: "btn btn-primary" }, t("dashboard.savedPanels.save")),
      button(t("common.cancel"), () => dialog.close(), "ghost"),
    ),
  ));
  dialog.addEventListener("close", () => {
    dialog.remove();
    if (!document.querySelector("dialog[open]") && opener?.isConnected) opener.focus({ preventScroll: true });
  }, { once: true });
  container.append(dialog);
  dialog.showModal();
  name.focus();
}

/** `rename` shows only the title; otherwise title and parameters can be changed. */
export function openPanelEditor(container: HTMLElement, original: SavedPanel, changed: (panel: SavedPanel | null) => void, rename = false) {
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const selected = new Set(original.keys);
  const available = vehicleParametersReady() ? confirmedParameterKeys() : state.catalog.map((parameter) => parameter.key);
  const keys = [...new Set([...original.keys, ...available])];
  const name = h("input", { type: "text", value: original.title, required: true, maxLength: PANEL_TITLE_MAX });
  const error = h("p", { role: "alert", class: "small" });
  const count = h("p", { class: "muted small", role: "status" });
  const dialog = h("dialog", { class: "card sheet", "aria-labelledby": "edit-saved-panel-title" });
  const list = h("fieldset", { class: "pid-picker-list" });
  const search = h("input", {
    type: "search", class: "grow", placeholder: t("dashboard.pickerSearch"),
    "aria-label": t("dashboard.pickerSearch"), oninput: () => renderParameters(),
  });
  const renderCount = () => { count.textContent = t("dashboard.savedPanels.count", { n: selected.size }); };
  const renderParameters = () => {
    const visible = keys.filter((key) => pidMatches(key, search.value));
    list.replaceChildren(h("legend", null, t("dashboard.choose")),
      ...(visible.length ? visible.map((key) => h("label", { class: "check" },
        h("input", {
          type: "checkbox",
          checked: selected.has(key),
          onchange: (event: Event) => {
            if ((event.target as HTMLInputElement).checked) selected.add(key);
            else selected.delete(key);
            renderCount();
          },
        }), pidPickerText(key),
      )) : [h("p", { class: "muted small" }, t("dashboard.pickerNone"))]),
    );
  };
  renderParameters();
  renderCount();
  const submit = (event: Event) => {
    event.preventDefault();
    try {
      const result = updateNamedPanel(original, name.value, [...selected]);
      if (typeof result !== "string") {
        dialog.close();
        changed(result);
        toast(t("dashboard.savedPanels.updated"), "ok");
      } else error.textContent = t(`dashboard.savedPanels.${result}`);
    } catch {
      error.textContent = t("dashboard.savedPanels.writeFailed");
    }
  };
  dialog.append(h("form", { onsubmit: submit },
    h("h2", { id: "edit-saved-panel-title" }, t(rename ? "dashboard.savedPanels.rename" : "dashboard.savedPanels.editParameters")),
    h("label", { class: "field mt" }, h("span", { class: "label" }, t("dashboard.savedPanels.name")), name),
    rename ? "" : [count, h("div", { class: "row" }, search), list],
    error,
    h("div", { class: "row wrap mt" },
      h("button", { type: "submit", class: "btn btn-primary" }, t("dashboard.savedPanels.saveChanges")),
      button(t("common.cancel"), () => dialog.close(), "ghost"),
    ),
  ));
  dialog.addEventListener("close", () => {
    dialog.remove();
    if (!document.querySelector("dialog[open]") && opener?.isConnected) opener.focus({ preventScroll: true });
  }, { once: true });
  container.append(dialog);
  dialog.showModal();
  name.focus();
}

/** Deletes without a question; the "Desfazer" button puts the panel back where it was. */
export function deletePanel(panel: SavedPanel, changed: (panel: SavedPanel | null) => void, refresh: () => void) {
  const index = prefs().savedPanels.indexOf(panel);
  try {
    if (!removeNamedPanel(panel)) {
      toast(t("dashboard.savedPanels.missing"), "error");
      return;
    }
  } catch {
    toast(t("dashboard.savedPanels.writeFailed"), "error");
    return;
  }
  changed(null);
  toastAction(t("dashboard.savedPanels.deletedNamed", { name: panel.title }), t("dashboard.savedPanels.undo"), () => {
    try {
      if (typeof restoreNamedPanel(panel, index) === "string") toast(t("dashboard.savedPanels.duplicate"), "error");
      else {
        refresh();
        toast(t("dashboard.savedPanels.restored"), "ok");
      }
    } catch {
      toast(t("dashboard.savedPanels.writeFailed"), "error");
    }
  });
}

export function openPanelMenu(container: HTMLElement, panel: SavedPanel, actions: Record<"rename" | "edit" | "duplicate" | "remove", () => void>) {
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const dialog = h("dialog", { class: "card sheet", "aria-labelledby": "panel-menu-title" });
  const run = (action: () => void) => () => {
    dialog.close();
    action();
  };
  dialog.append(
    h("h2", { id: "panel-menu-title", "data-debug-private": "true" }, panel.title),
    h("p", { class: "muted small" }, t("dashboard.savedPanels.count", { n: panel.keys.length })),
    h("div", { class: "row wrap mt" },
      button(t("dashboard.savedPanels.rename"), run(actions.rename), "secondary"),
      button(t("dashboard.savedPanels.editParameters"), run(actions.edit), "secondary"),
      button(t("dashboard.savedPanels.duplicateAction"), run(actions.duplicate), "secondary"),
      button(t("dashboard.savedPanels.delete"), run(actions.remove), "danger"),
      button(t("common.cancel"), () => dialog.close(), "ghost"),
    ),
  );
  dialog.addEventListener("close", () => {
    dialog.remove();
    if (!document.querySelector("dialog[open]") && opener?.isConnected) opener.focus({ preventScroll: true });
  }, { once: true });
  container.append(dialog);
  dialog.showModal();
}

/** The "Opções" button of one saved panel: rename, edit, copy or delete. */
export function panelMenuButton(page: HTMLElement, panel: SavedPanel, changed: (panel: SavedPanel | null) => void, refresh: () => void) {
  const copy = () => {
    try {
      const result = duplicateNamedPanel(panel, t("dashboard.savedPanels.copyWord"));
      if (typeof result === "string") toast(t("dashboard.savedPanels.missing"), "error");
      else {
        refresh();
        toast(t("dashboard.savedPanels.duplicated", { name: result.title }), "ok");
      }
    } catch {
      toast(t("dashboard.savedPanels.writeFailed"), "error");
    }
  };
  return button(t("dashboard.savedPanels.options"), () => openPanelMenu(page, panel, {
    rename: () => openPanelEditor(page, panel, changed, true),
    edit: () => openPanelEditor(page, panel, changed),
    duplicate: copy,
    remove: () => deletePanel(panel, changed, refresh),
  }), "ghost", {
    "aria-label": t("dashboard.savedPanels.optionsNamed", { name: panel.title }),
    "data-debug-private": "true",
  });
}
