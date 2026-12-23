// Trouble codes: read / clear DTCs, freeze frame and code lookup.
import { canExportHistoryItem } from "../recording-owner";
import { diagnosticRequest, invalidateDiagnostics, readingContext } from "../reading-context";
import { api, type DtcInfo, type TestResult } from "../api";
import { fmtNum, getLang, pidText, t } from "../i18n";
import { emit, isDemo, on, state } from "../store";
import { totalCodes } from "../dtc-count";
import { dtcPatterns } from "../dtcpatterns";
import { compareMode06, mode06Margin, mode06Result, summarizeMode06 } from "../mode06";
import { mode06Hints } from "../mode06hints";
import { freezeSentence, readFreezeWithCodes } from "../freeze";
import { copyCard, drawCard, type Line } from "../share";
import { findingLine, findingList } from "./findings";
import { makerInfoAdvice, needsMakerInfo } from "../dtcadvice";
import { busy, button, clear, confirmSheet, errorText, fmtValue, h, infoTip, notConnected, pidTip, section, toast, unitOf } from "../ui";

/** `moment`: what the car was doing when this code was recorded. */
function dtcItem(d: DtcInfo, moment?: string | null): HTMLElement {
  return h(
    "li",
    { class: "dtc" },
    h("span", { class: `code code-${d.code[0]}` }, d.code),
    h(
      "div",
      null,
      h("p", { class: "dtc-desc" }, d.description),
      moment ? h("p", { class: "small dtc-moment" }, moment) : null,
      h(
        "p",
        { class: "muted small" },
        `${t("dtc.system")}: ${d.system} · `,
        h("span", { class: `badge ${d.generic ? "" : "badge-warn"}` }, d.generic ? t("dtc.generic") : t("dtc.specific")),
        d.brand ? h("span", { class: "badge" }, t("dtc.brandTable", { brand: d.brand.toUpperCase() })) : null,
      ),
      d.brand && !d.generic ? h("p", { class: "muted small" }, t("dtc.brandTableNote")) : null,
      !d.translated && t("dtc.notTranslated") ? h("p", { class: "muted small" }, t("dtc.notTranslated")) : null,
      needsMakerInfo(d) ? h("p", { class: "small dtc-maker-info" }, makerInfoAdvice([d.code], state.vehicle?.vinInfo?.manufacturer)) : null,
    ),
  );
}

const hex = (n: number) => `$${n.toString(16).toUpperCase().padStart(2, "0")}`;

export function monitorName(r: TestResult): string {
  const idx = Math.max(1, r.index);
  const bankSensor = { bank: Math.floor((idx - 1) / 4) + 1, sensor: ((idx - 1) % 4) + 1 };
  return t(`mode06.groups.${r.group}`, { n: r.index, id: hex(r.mid), ...bankSensor });
}

export function testName(r: TestResult): string {
  return r.test ? t(`mode06.tests.${r.test}`) : t("mode06.manufacturerTest", { id: hex(r.tid) });
}

function decimals(r: TestResult): number {
  const span = Math.max(Math.abs(r.min), Math.abs(r.max), Math.abs(r.value));
  if (!r.scaled || Number.isInteger(r.value) && Number.isInteger(r.min) && Number.isInteger(r.max)) return 0;
  return span >= 100 ? 1 : span >= 1 ? 2 : 3;
}

export function fmtTest(r: TestResult, v: number): string {
  return `${fmtNum(v, decimals(r))}${r.unit ? ` ${r.unit}` : ""}`;
}

/** Set by the global search: a code to look up when the screen opens. */
let pendingCode: string | null = null;
export function openDtcLookup(code: string) {
  pendingCode = code;
  // Already on that screen: no hashchange would fire, so send one.
  if (location.hash === "#/diagnostics") window.dispatchEvent(new HashChangeEvent("hashchange"));
  else location.hash = "#/diagnostics";
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  page.append(h("h1", null, t("dtc.title")), h("p", { class: "lead" }, t("dtc.intro")));

  // Lookup works offline, even without a connection.
  const lookupResult = h("div");
  const lookupInput = h("input", { type: "text", placeholder: t("dtc.lookupPlaceholder"), maxlength: 5, "aria-label": t("dtc.lookup") });
  let lookupSeq = 0;
  const doLookup = async () => {
    clear(lookupResult);
    const code = lookupInput.value.trim().toUpperCase();
    if (!/^[PCBU][0-3][0-9A-F]{3}$/.test(code)) {
      lookupResult.append(h("p", { class: "muted" }, t("dtc.lookupInvalid")));
      return;
    }
    const seq = ++lookupSeq;
    try {
      const d = await api.describeDtc(code, getLang());
      // A newer lookup started meanwhile: show only that one.
      if (seq !== lookupSeq) return;
      lookupResult.append(h("ul", { class: "dtc-list" }, dtcItem(d)));
    } catch (e) {
      if (seq === lookupSeq) lookupResult.append(h("p", { class: "muted" }, errorText(e)));
    }
  };
  lookupInput.addEventListener("keydown", (e) => e.key === "Enter" && doLookup());
  if (pendingCode) {
    lookupInput.value = pendingCode;
    pendingCode = null;
    void doLookup();
    requestAnimationFrame(() => lookupInput.scrollIntoView({ block: "center" }));
  }
  const lookupCard = section(
    t("dtc.lookup"),
    h("div", { class: "row" }, lookupInput, button(t("common.search"), doLookup, "secondary")),
    lookupResult,
  );

  if (state.connection !== "connected") {
    page.append(notConnected(), lookupCard);
    return;
  }

  const lists = h("div", { class: "dtc-columns" });
  // What the codes say together (only when a known combination is there).
  const patternsBox = h("div");
  const freezeBox = h("div");

  const renderLists = () => {
    clear(lists);
    const r = state.dtcs;
    const frozen = state.freeze?.dtc?.code;
    const moment = state.freeze && freezeSentence(state.freeze);
    const col = (title: string, desc: string, items: DtcInfo[] | undefined, partial: boolean) =>
      h(
        "section",
        { class: "card" },
        h("h2", null, title, " ", infoTip(desc), items ? h("span", { class: "count" }, String(items.length)) : null),
        partial ? h("p", { class: "warn-text" }, t("report.codesPartialRead")) : null,
        !items
          ? h("p", { class: "muted" }, t(r ? "dtc.unavailable" : "dtc.notRead"))
          : items.length
            ? h("ul", { class: "dtc-list" }, items.map((d) => dtcItem(d, d.code === frozen ? moment : null)))
            : partial ? null : h("p", { class: "ok-text" }, t("dtc.noCodes")),
      );
    lists.append(
      col(t("dtc.stored"), t("dtc.storedDesc"), r?.storedAvailable === false && r.quality?.[0] !== "partial" ? undefined : r?.stored, r?.quality?.[0] === "partial"),
      col(t("dtc.pending"), t("dtc.pendingDesc"), r?.pendingAvailable === false && r.quality?.[1] !== "partial" ? undefined : r?.pending, r?.quality?.[1] === "partial"),
      col(t("dtc.permanent"), t("dtc.permanentDesc"), r?.permanentSupported === false && r.quality?.[2] !== "partial" ? undefined : r?.permanent, r?.quality?.[2] === "partial"),
    );
    clear(patternsBox);
    const patterns = dtcPatterns(r);
    if (patterns.length) patternsBox.append(section(t("findings.dtcPatterns"), findingList(patterns), h("p", { class: "muted small" }, t("dashboard.findingsDisclaimer"))));
  };

  const renderFreeze = () => {
    clear(freezeBox);
    const f = state.freeze;
    if (!f) return;
    if (!f.dtc) {
      freezeBox.append(h("p", { class: "muted" }, t("dtc.freezeFrameNone")));
      return;
    }
    freezeBox.append(
      h("p", null, `${t("dtc.causedBy")}: `, h("strong", null, f.dtc.code), ` — ${f.dtc.description}`),
      h(
        "table",
        { class: "table" },
        h(
          "tbody",
          null,
          f.values.map((v) =>
            h("tr", null, h("th", null, pidText(v.key).name, " ", pidTip(v.key)), h("td", { class: "num" }, `${fmtValue(v.key, v.value)} ${unitOf(v.key)}`)),
          ),
        ),
      ),
    );
  };

  // Picture of the codes (and the freeze frame, if read) for a mechanic.
  const copyCodes = (btn: HTMLButtonElement) => {
    if (isDemo()) return;
    void busy(btn, async () => {
      const r = state.dtcs;
      if (!r) {
        toast(t("share.readFirst"), "info");
        return;
      }
      const lines: Line[] = [];
      const block = (title: string, items: DtcInfo[], available?: boolean, partial = false) => {
        lines.push({ text: `${title}: ${partial ? t("report.codesPartialRead") : available === false ? t("dtc.unavailable") : items.length}`, bold: true, gap: true });
        for (const d of items) lines.push({ tag: d.code, text: d.description });
      };
      block(t("dtc.stored"), r.stored, r.storedAvailable, r.quality?.[0] === "partial");
      block(t("dtc.pending"), r.pending, r.pendingAvailable, r.quality?.[1] === "partial");
      if (r.permanent.length || r.quality?.[2] === "partial") block(t("dtc.permanent"), r.permanent, r.permanentSupported, r.quality?.[2] === "partial");
      const patterns = dtcPatterns(r);
      if (patterns.length) {
        lines.push({ text: t("findings.dtcPatterns"), bold: true, gap: true });
        for (const p of patterns) lines.push({ text: findingLine(p) });
      }
      const f = state.freeze;
      if (f?.dtc) {
        lines.push({ text: `${t("dtc.freezeFrame")} (${f.dtc.code})`, bold: true, gap: true });
        for (const v of f.values.slice(0, 8)) lines.push({ text: `${pidText(v.key).name}: ${fmtValue(v.key, v.value)} ${unitOf(v.key)}` });
      }
      lines.push({ text: t("share.dtcNote"), muted: true, gap: true });
      const { current } = readingContext();
      const allowed = () => !disposed && current() && canExportHistoryItem() && state.dtcs === r && state.freeze === f;
      if (allowed()) await copyCard(drawCard(t("dtc.title"), lines), "obd2-codigos", allowed);
    });
  };
  const shareBtn: HTMLButtonElement = button(t("share.copy"), () => copyCodes(shareBtn), "ghost", { title: t(isDemo() ? "share.demo" : "share.help"), disabled: isDemo() });

  /** What clearing erases, with a way to keep it: afterwards the codes are gone. */
  const clearDetails = (): HTMLElement => {
    const r = state.dtcs;
    if (!r) return h("p", { class: "warn-text" }, t("dtc.clearUnread"));
    const erased = [...new Map([...r.stored, ...r.pending].map((d) => [d.code, d])).values()];
    const permanent = [...new Set(r.permanent.map((d) => d.code))];
    const copyBtn: HTMLButtonElement = button(t("dtc.clearCopyFirst"), () => copyCodes(copyBtn), "ghost", { title: t(isDemo() ? "share.demo" : "share.help"), disabled: isDemo() });
    return h(
      "div",
      { class: "clear-details" },
      erased.length
        ? [h("p", null, h("strong", null, t("dtc.clearList"))), h("ul", null, erased.map((d) => h("li", null, h("strong", null, d.code), " ", d.description)))]
        : h("p", { class: "muted" }, t("dtc.clearNone")),
      permanent.length ? h("p", { class: "muted small" }, t("dtc.clearPermanent", { codes: permanent.join(", ") })) : null,
      erased.length ? copyBtn : null,
    );
  };

  let disposed = false;
  const readBtn = button(t("dtc.readCodes"), async () => {
    const latest = diagnosticRequest("dtcs");
    const current = () => !disposed && latest();
    if (!current()) return;
    await busy(readBtn, async () => {
      const r = await api.readDtcs(getLang());
      if (!current()) return;
      state.dtcs = r;
      renderLists();
      // The moment of the fault comes along, without another click.
      await readFreezeWithCodes(r);
    });
  }, "primary");
  const clearBtn = button(t("dtc.clearCodes"), async () => {
    const { current, connectionId, linkRevision } = readingContext();
    if (!current()) return;
    const ok = await confirmSheet(t("dtc.clearConfirm"), { title: t("dtc.clearConfirmTitle"), kind: "warning", okLabel: t("dtc.clearCodes"), cancelLabel: t("common.cancel"), details: clearDetails() }).catch(() => false);
    if (!ok || disposed || !current()) return;
    await busy(clearBtn, async () => {
      try {
        await api.clearDtcs(connectionId, linkRevision);
      } catch (e) {
        // Demo: say where the virtual engine is switched off.
        const demo = state.adapter?.transport.startsWith("Demo");
        if (demo && (e as { code?: string })?.code === "engine_running") throw new Error(`${errorText(e)} ${t("dtc.engineRunningDemo")}`);
        throw e;
      }
      if (!current()) return;
      invalidateDiagnostics();
      state.dtcs = null;
      state.freeze = null;
      state.mode06 = null;
      // Clearing also resets the readiness monitors: the old list is stale.
      state.readiness = null;
      emit("dtcs");
      // Read again inside busy() to show whether the codes are really gone.
      const latest = diagnosticRequest("dtcs");
      const after = await api.readDtcs(getLang()).catch(() => null);
      if (!latest()) return;
      state.dtcs = after;
      emit("dtcs");
      await readFreezeWithCodes(after);
      // Permanent codes always stay after clearing: they do not mean it came back.
      const back = after ? totalCodes({ ...after, permanent: [] }) : 0;
      const checked = after && after.storedAvailable !== false && after.pendingAvailable !== false;
      toast(back ? t("dtc.clearedSomeBack", { count: back }) : checked ? t("dtc.clearedConfirmed") : t("dtc.cleared"), back || !checked ? "info" : "ok");
      if (!disposed) {
        renderLists();
        renderFreeze();
        renderMode06();
      }
    });
  }, "danger");
  const ffBtn = button(t("dtc.readFreezeFrame"), async () => {
    const latest = diagnosticRequest("freeze");
    const current = () => !disposed && latest();
    if (!current()) return;
    const f = await busy(ffBtn, () => api.readFreezeFrame(getLang()));
    // A late answer must not land on another car's connection.
    if (f && current()) {
      state.freeze = f;
      renderLists();
      renderFreeze();
    }
  }, "secondary");

  const m06Box = h("div");
  const renderMode06 = () => {
    clear(m06Box);
    const list = state.mode06;
    if (!list) return;
    if (!list.length) {
      m06Box.append(h("p", { class: "muted" }, t("mode06.none")));
      return;
    }
    const { passed, failed, notRun } = summarizeMode06(list);
    const total = passed + failed;
    if (total) {
      m06Box.append(h(
        "p",
        { class: failed ? "warn-text" : "ok-text" },
        failed ? t("mode06.summaryFailed", { failed, total }) : t("mode06.summaryOk", { total }),
      ));
    }
    if (notRun) m06Box.append(h("p", { class: "muted" }, t("mode06.summaryPending", { total: notRun })));
    const near = list.filter((r) => mode06Margin(r)?.near).length;
    if (near) m06Box.append(h("p", { class: "warn-text" }, t("mode06.nearSummary", { total: near })));
    const hints = mode06Hints(list);
    if (hints.length) m06Box.append(h("h4", null, t("mode06.hints")), findingList(hints));
    m06Box.append(
      h(
        "div",
        { class: "table-wrap" },
        h(
          "table",
          { class: "table" },
          h(
            "thead",
            null,
            h("tr", null, [t("mode06.monitor"), t("mode06.test"), t("mode06.value"), t("mode06.limits"), t("mode06.result")].map((c) => h("th", null, c))),
          ),
          h(
            "tbody",
            null,
            [...list].sort(compareMode06).map((r) => {
              const result = mode06Result(r);
              const margin = mode06Margin(r);
              const pos = margin?.position === undefined ? null : Math.round(margin.position * 100);
              return h(
                "tr",
                { class: result === "failed" ? "row-fail" : "" },
                h("td", null, monitorName(r)),
                h("td", { title: r.scaled ? "" : t("mode06.rawNote") }, testName(r), r.scaled ? null : " *"),
                h("td", { class: "num" }, fmtTest(r, r.value)),
                h(
                  "td",
                  { class: "num muted" },
                  `${fmtTest(r, r.min)} … ${fmtTest(r, r.max)}`,
                  pos === null
                    ? null
                    : h(
                      "span",
                      { class: `m06-bar${margin?.near ? " near" : ""}`, role: "img", "aria-label": t("mode06.marginBar", { pos }), title: t("mode06.marginBar", { pos }) },
                      h("span", { style: `left:${pos}%` }),
                    ),
                ),
                h(
                  "td",
                  null,
                  result === "notRun"
                    ? h("span", { class: "badge", title: t("mode06.notRunHelp") }, t("mode06.notRun"))
                    : h("span", { class: `badge ${result === "passed" ? "badge-ok" : "badge-danger"}` }, t(`mode06.${result}`)),
                  margin?.near ? h("span", { class: "badge badge-warn", title: t("mode06.nearLimitHelp") }, t("mode06.nearLimit")) : null,
                ),
              );
            }),
          ),
        ),
      ),
      h("p", { class: "muted small" }, t("mode06.note")),
    );
  };
  const isCan = () => {
    const n = (state.adapter?.protocol_number ?? "").replace(/^A/, "");
    return ["6", "7", "8", "9"].includes(n);
  };
  const m06Btn = button(t("mode06.read"), async () => {
    const latest = diagnosticRequest("mode06");
    const current = () => !disposed && latest();
    if (!current()) return;
    const { connectionId, linkRevision } = state;
    const r = await busy(m06Btn, () => api.readMode06(connectionId, linkRevision));
    if (r && current()) {
      state.mode06 = r;
      renderMode06();
    }
  }, "secondary");
  const updateCan = () => { m06Btn.disabled = !isCan() || state.connection !== "connected"; };
  updateCan();

  page.append(
    h("div", { class: "toolbar" }, readBtn, clearBtn, shareBtn),
    lists,
    patternsBox,
    section(t("dtc.freezeFrame"), h("p", { class: "muted small" }, t("dtc.freezeFrameDesc")), ffBtn, freezeBox),
    section(
      t("mode06.title"),
      h("p", { class: "muted small" }, t("mode06.desc")),
      isCan() ? null : h("p", { class: "muted small" }, t("mode06.onlyCan")),
      m06Btn,
      m06Box,
    ),
    lookupCard,
  );
  renderLists();
  renderFreeze();
  renderMode06();
  // Codes read before a language change come back described in the new language.
  const refresh = () => {
    renderLists();
    renderFreeze();
    renderMode06();
  };
  const offs = [on("dtcs", refresh), on("units", refresh), on("connection", updateCan)];
  return () => { disposed = true; offs.forEach(off => off()); };
}

/** Describes the codes already on screen again in the current language. */
export async function relocalizeDtcs() {
  const lang = getLang();
  const again = async (d: DtcInfo): Promise<DtcInfo> => {
    try {
      return await api.describeDtc(d.code, lang);
    } catch {
      return d;
    }
  };
  const r = state.dtcs;
  const f = state.freeze;
  if (!r && !f?.dtc) return;
  if (r) {
    const [stored, pending, permanent] = await Promise.all([r.stored, r.pending, r.permanent].map((items) => Promise.all(items.map(again))));
    if (state.dtcs === r && getLang() === lang) state.dtcs = { ...r, stored, pending, permanent };
  }
  if (f?.dtc) {
    const dtc = await again(f.dtc);
    if (state.freeze === f && getLang() === lang) state.freeze = { ...f, dtc };
  }
  emit("dtcs");
}
