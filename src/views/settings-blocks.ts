// The blocks of the Settings screen that other parts of the program open.
import { t } from "../i18n";

/** Each block and the text key of its title. */
export const SETTINGS_BLOCKS = {
  appearance: "settings.appearance",
  profiles: "profiles.title",
  units: "units.title",
  connection: "settings.connection",
  link: "linkOpt.title",
  prices: "cost.title",
  alerts: "settings.alerts",
  privacy: "ai.privacyTitle",
} as const;
export type SettingsBlock = keyof typeof SETTINGS_BLOCKS;

let pending: SettingsBlock | null = null;

/** Opens the Settings screen on a block, also when it is already open. */
export function openSettings(block: SettingsBlock) {
  pending = block;
  const page = document.querySelector<HTMLElement>(".settings-index")?.parentElement;
  if (page) showPendingBlock(page);
  else location.hash = "#/settings";
}

/** Brings the requested block, if any, to the top of the screen. */
export function showPendingBlock(page: HTMLElement) {
  if (!pending) return;
  const title = t(SETTINGS_BLOCKS[pending]);
  pending = null;
  const block = [...page.querySelectorAll<HTMLElement>(":scope > section > h2")].find((el) => el.textContent === title)?.parentElement;
  requestAnimationFrame(() => block?.scrollIntoView({ block: "start" }));
}
