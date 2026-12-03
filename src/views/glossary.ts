// Glossary: every parameter, readiness monitor and technical term explained.
import { msgs, pidText, t } from "../i18n";
import { makerOffered } from "../maker";
import { normalize } from "../search";
import { on, state } from "../store";
import { clear, h, pidDetails, pidMatches, section } from "../ui";
import type { Category } from "../api";

/** Set by the global search: text to put in the search box, entry to scroll to. */
let pending: { query?: string; anchor?: string } | null = null;
export function openGlossary(query?: string, anchor?: string) {
  pending = { query, anchor };
  // Already on that screen: no hashchange would fire, so send one.
  if (location.hash === "#/glossary") window.dispatchEvent(new HashChangeEvent("hashchange"));
  else location.hash = "#/glossary";
}

const CATS: Category[] = ["engine", "fuel", "air", "temperature", "emissions", "electrical", "vehicle"];

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  const body = h("div");
  const search = h("input", { type: "search", placeholder: t("common.search"), "aria-label": t("common.search"), class: "grow" });
  page.append(h("h1", null, t("glossary.title")), h("p", { class: "lead" }, t("glossary.intro")), h("div", { class: "row" }, search), body);

  const match = (q: string, ...texts: string[]) => !q || texts.some((x) => normalize(x).includes(q));

  const pidList = (keys: string[]) => h("dl", { class: "glossary" }, keys.flatMap((key) => {
    const p = pidText(key);
    const details = [p.short === p.name ? "" : p.short, pidDetails(key)].filter(Boolean).join(" · ");
    return [
      h("dt", { id: `pid-${key}` }, p.name, details ? h("span", { class: "muted small" }, ` · ${details}`) : null),
      h("dd", null, p.desc, p.typical && p.typical !== "—" ? h("span", { class: "typical" }, `${t("glossary.typical")}: ${p.typical}`) : null,
        p.note ? h("div", { class: "muted small" }, p.note) : null),
    ];
  }));

  const render = () => {
    clear(body);
    const q = normalize(search.value);

    const terms = msgs().terms.filter((x) => match(q, x.term, x.desc));
    if (terms.length) {
      body.append(section(t("glossary.terms"), h("dl", { class: "glossary" }, terms.flatMap((x) => [h("dt", null, x.term), h("dd", null, x.desc)]))));
    }

    const pidSection = section(t("glossary.parameters"));
    let anyPid = false;
    for (const cat of CATS) {
      const items = state.catalog.filter((m) => m.category === cat && pidMatches(m.key, q));
      if (!items.length) continue;
      anyPid = true;
      pidSection.append(
        h("h3", null, t(`categories.${cat}`)),
        pidList(items.map((m) => m.key)),
      );
    }
    if (anyPid) body.append(pidSection);
    const maker = [...state.maker.values()].filter((p) => (makerOffered(p) || state.liveKeys.includes(p.key)) && pidMatches(p.key, q));
    if (maker.length) body.append(section(t("categories.maker"), pidList(maker.map((p) => p.key))));

    const mons = Object.entries(msgs().monitors).filter(([, m]) => match(q, m.name, m.desc));
    if (mons.length) {
      body.append(section(t("glossary.monitorsTitle"), h("dl", { class: "glossary" }, mons.flatMap(([, m]) => [h("dt", null, m.name), h("dd", null, m.desc)]))));
    }
    if (!body.childElementCount) body.append(h("p", { class: "muted", role: "status" }, t("search.none")));
  };
  search.addEventListener("input", render);
  const want = pending;
  pending = null;
  if (want?.query) search.value = want.query;
  render();
  if (want?.anchor) {
    const el = document.getElementById(want.anchor);
    if (el) {
      el.classList.add("flash");
      requestAnimationFrame(() => el.scrollIntoView({ block: "center" }));
    }
  }
  return on("maker", render);
}
