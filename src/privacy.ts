import { api } from "./api";

/**
 * The privacy switch of Settings, kept here so names of saved files can
 * follow it without asking the program each time. Starts as "private" (the
 * safe side) until the real choice is read.
 */
let current: "private" | "full" = "private";

export function exportPrivacy(): "private" | "full" {
  return current;
}

export function setExportPrivacy(privacy: "private" | "full") {
  current = privacy;
}

export async function loadExportPrivacy() {
  try {
    current = await api.getPrivacy();
  } catch {
    /* keeps "private" */
  }
}
