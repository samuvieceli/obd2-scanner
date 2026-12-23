// "Connect when the program opens" and "Reconnect if it drops": the same
// checkboxes on the Connection screen and in Settings.
import { t } from "../i18n";
import { prefs, savePrefs } from "../prefs";
import { notSaving, state } from "../store";
import { h, infoTip, toast } from "../ui";

export type ConnectionChoice = "autoConnect" | "autoReconnect";

export function connectionChoice(key: ConnectionChoice): { label: HTMLElement; sync: () => void } {
  const locked = () => notSaving() || state.deletingProfile;
  const input = h("input", {
    type: "checkbox",
    onchange: () => {
      if (locked()) {
        input.checked = prefs()[key];
        toast(t("carSave.importBlocked"), "info");
        return;
      }
      savePrefs({ [key]: input.checked });
    },
  });
  const sync = () => {
    input.checked = prefs()[key];
    input.disabled = locked();
  };
  sync();
  return { label: h("label", { class: "check" }, input, h("span", null, t(`link.${key}`)), infoTip(t(`link.${key}Help`))), sync };
}
