// Global search window, opened by Ctrl+F, Ctrl+K or the search button in the
// top bar. Finds screens, guided tests, ready-made panels, blocks of Settings, parameters (PIDs), glossary terms, readiness
// monitors and trouble codes; Enter or a click opens the right screen.
import { api } from "../api";
import { getLang, msgs, t } from "../i18n";
import { makerOffered } from "../maker";
import type { PresetId } from "../presets";
import { isDtcCode, search, type Entry, type Kind } from "../search";
import { isDemo, state } from "../store";
import { clear, h, openModal, pidEntry, type Modal } from "../ui";
import { openDtcLookup } from "./diagnostics";
import { openGlossary } from "./glossary";
import { openDocs } from "./docs-route";
import { GUIDED_TESTS, openGuidedTest, type GuidedTestId } from "./guided";
import { openSettings, SETTINGS_BLOCKS, type SettingsBlock } from "./settings-blocks";
import { openPanel, panelKeys } from "./verify";

let open: Modal | null = null;
let screens: string[] = [];

function entries(): Entry[] {
  // Everyday words people type for each function ("preço", "superaquecimento").
  const words: Record<string, Record<string, string>> = msgs().search.words;
  const fn = (kind: Kind, id: string, title: string, detail?: string): Entry => ({ kind, id, title, detail, keywords: words[kind]?.[id] });
  const out: Entry[] = screens.map((id) => fn("screen", id, t(`nav.${id}`)));
  for (const id of GUIDED_TESTS) out.push(fn("test", id, t(`guided.tabs.${id}`)));
  // A recording shows its own readings: no panel to choose, and no panel without a single reading.
  if (!state.playback) {
    for (const id of Object.keys(msgs().search.words.panel) as PresetId[]) {
      if (panelKeys(id).length) out.push(fn("panel", id, t(`dashboard.preset.${id}.name`), t(`dashboard.preset.${id}.help`)));
    }
  }
  for (const [id, title] of Object.entries(SETTINGS_BLOCKS)) {
    if (id !== "privacy" || !isDemo()) out.push(fn("setting", id, t(title)));
  }
  for (const { key } of state.catalog) out.push(pidEntry(key));
  for (const p of state.maker.values()) {
    if (makerOffered(p) || state.liveKeys.includes(p.key)) out.push(pidEntry(p.key));
  }
  for (const x of msgs().terms) out.push({ kind: "term", id: x.term, title: x.term, detail: x.desc });
  for (const [id, m] of Object.entries(msgs().monitors)) out.push({ kind: "monitor", id, title: m.name, detail: m.desc });
  // Codes already read from the car.
  const d = state.dtcs;
  if (d) {
    for (const c of [...d.stored, ...d.pending, ...d.permanent]) {
      if (!out.some((e) => e.kind === "dtc" && e.id === c.code)) out.push({ kind: "dtc", id: c.code, title: c.code, detail: c.description });
    }
  }
  return out;
}

function go(e: Entry) {
  close();
  switch (e.kind) {
    case "screen":
      location.hash = `#/${e.id}`;
      break;
    case "test":
      openGuidedTest(e.id as GuidedTestId);
      break;
    case "panel":
      openPanel(e.id as PresetId);
      break;
    case "setting":
      openSettings(e.id as SettingsBlock);
      break;
    case "pid":
      openGlossary(undefined, `pid-${e.id}`);
      break;
    case "term":
    case "monitor":
      openGlossary(e.title);
      break;
    case "dtc":
      openDtcLookup(e.id);
      break;
    case "doc": {
      const [doc, anchor] = e.id.split("#");
      openDocs(doc, anchor);
      break;
    }
  }
}

export function close() {
  const modal = open;
  open = null;
  modal?.close();
}

export function openSearch() {
  if (open) {
    open.dialog.querySelector("input")?.select();
    return;
  }
  const all = entries();
  const input = h("input", {
    type: "search",
    class: "search-input",
    placeholder: t("search.placeholder"),
    "aria-label": t("search.title"),
    autocomplete: "off",
    spellcheck: "false",
  });
  const list = h("ul", { class: "search-results", role: "listbox", "aria-label": t("search.title") });
  let shown: Entry[] = [];
  let items: HTMLLIElement[] = [];
  let sel = 0;
  let seq = 0;

  const syncSelection = (scroll = false) => {
    items.forEach((li, i) => {
      const active = i === sel;
      li.classList.toggle("on", active);
      li.setAttribute("aria-selected", active ? "true" : "false");
    });
    if (scroll) items[sel]?.scrollIntoView({ block: "nearest" });
  };

  const paint = () => {
    clear(list);
    items = [];
    const q = input.value.trim();
    if (!q) {
      list.append(h("li", { class: "muted small search-hint" }, t("search.hint")));
      return;
    }
    if (!shown.length) {
      list.append(h("li", { class: "muted search-hint" }, t("search.none")));
      return;
    }
    shown.forEach((e, i) => {
      const li = h(
        "li",
        {
          role: "option",
          class: `search-item ${i === sel ? "on" : ""}`,
          "aria-selected": i === sel ? "true" : "false",
          onmousedown: (ev: Event) => {
            ev.preventDefault();
            go(e);
          },
          onmousemove: () => {
            if (sel !== i) {
              sel = i;
              syncSelection(false);
            }
          },
        },
        h("span", { class: `search-kind kind-${e.kind}` }, t(`search.kinds.${e.kind}`)),
        h(
          "span",
          { class: "search-text" },
          h("strong", null, e.title),
          e.alias && e.alias !== e.title ? h("span", { class: "muted" }, ` · ${e.alias}`) : "",
          e.detail ? h("span", { class: "muted small search-detail" }, e.detail) : "",
        ),
      );
      items.push(li);
      list.append(li);
    });
    items[sel]?.scrollIntoView({ block: "nearest" });
  };

  const update = async () => {
    const q = input.value.trim();
    const mine = ++seq;
    shown = search(q, all);
    sel = 0;
    paint();
    // A full code is looked up in the code list even when it was not read.
    if (isDtcCode(q) && !shown.some((e) => e.kind === "dtc" && e.id === q.toUpperCase())) {
      try {
        const d = await api.describeDtc(q.toUpperCase(), getLang());
        if (mine !== seq) return;
        shown = [{ kind: "dtc", id: d.code, title: d.code, detail: d.description }, ...shown];
        paint();
      } catch {
        /* offline lookup failed: keep the other results */
      }
    }
  };

  input.addEventListener("input", () => void update());
  input.addEventListener("keydown", (e) => {
    if (e.key === "Tab") {
      // The search field is the only tab stop. Results use the arrow keys.
      e.preventDefault();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!shown.length) return;
      sel = (sel + (e.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length;
      syncSelection(true);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (shown[sel]) go(shown[sel]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });

  const modal = openModal([
    h(
      "div",
      { class: "card sheet search-sheet" },
      input,
      list,
      h("p", { class: "muted small search-keys" }, t("search.keys")),
    ),
  ], { label: t("search.title"), className: "overlay-top", closeOnBackdrop: "mousedown", onClose: () => { if (open === modal) open = null; } });
  open = modal;
  void import("../docs").then(({ docSections }) => {
    if (open !== modal) return;
    for (const { doc, heading } of docSections(getLang())) {
      all.push({ kind: "doc", id: doc.id + "#" + heading.id, title: heading.text, detail: t(`docs.list.${doc.id}.title`) });
    }
    if (input.value.trim() && !isDtcCode(input.value.trim())) void update();
  }).catch(() => { /* other results remain searchable */ });
  paint();
  input.focus();
}

/** Ctrl+F and Ctrl+K open the search from anywhere. */
export function initSearch(routeIds: string[]) {
  screens = routeIds;
  document.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
    if (e.key.toLowerCase() !== "f" && e.key.toLowerCase() !== "k") return;
    e.preventDefault();
    if (document.body.classList.contains("mini-mode") || (!open && document.querySelector("dialog:modal, [role='dialog'][aria-modal='true']"))) return;
    openSearch();
  });
}
