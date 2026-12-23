// "Viagem" screen: start and end a trip with one button, then see what it
// cost and why (consumption and efficiency only), with a report (PDF),
// spreadsheet (CSV) and image card. Saved recordings can be analysed the
// same way. The automatic trip history (every drive) is at the bottom.
import { exportPolicy } from "../privacy";
import { pickExport, pickRecording } from "../file-dialog";
import { api, type Session } from "../api";
import { drivesOf, fuelGroup, usualKmPerL } from "../drives";
import { fmtNum, getLang, pidText, t } from "../i18n";
import { fuelReading, validFuelSnapshot } from "../fuel-calculation";
import { isDieselFuel } from "../fuels";
import { advantage, analyze, applyCuts, compare, keepOnly, logFromFrames, seriesOf, winner, type CompareRow, type Cut, type JourneyAnalysis, type JourneyLog } from "../journey";
import { active, activeTotals, canReadTrip, endJourney, finalSavePending, pendingFinalJourney, queueJourneyEdit, recovery, recoverJourneys, retryFinalJourney, setJourneyTotals, startJourney, tripProfileMatches } from "../journey-live";
import { deleteJourney, listJourneys, loadLog, saveJourney, storeJourney, type JourneyMeta } from "../journey-store";
import { prefs, profile } from "../prefs";
import { canImportVehicleData, importOwner as resolveImportOwner } from "../recording-owner";
import { copyCard, drawCard } from "../share";
import { isDemo, notSaving, on, state } from "../store";
import { checkView, quickCheckResult, quickCheckRunning, startQuickCheck } from "./quick-check";
import { busy, button, clear, displayValue, fmtValue, h, infoTip, section, timestampForFile, toast, unitOf } from "../ui";
import { coverageNote, coverageText, driveHistorySection, distanceText, economyText, moneyText, volumeText } from "./drive-history";
import { COMPLETE_SHARE, fuelCoverage, fuelCoverageShare } from "../fuel-coverage";
import {
  bandRows,
  buildJourneyCsv,
  buildJourneyReportHtml,
  cardLines,
  chartNodes,
  drivingRows,
  durationText,
  engineRows,
  journeyCost,
  journeyTitle,
  endedRows,
  mainRows,
  splitRows,
  tipText,
  trustNotes,
  type Row,
} from "./journey-report";
import { fuelPriceField, missingPrices } from "./fuel-price";
import { openReport } from "./sessions";
import { clock, seriesSvgNode } from "./report";
import { consumption } from "../units";
import { tripCost } from "../cost";

/** Trip open in the analysis view; kept while the user visits other screens. */
let openId: string | null = null;
/** Two trips shown side by side (instead of one analysis). */
let compareIds: [string, string] | null = null;
/** Trips ticked in the list for comparing (at most two). */
let picked: string[] = [];
let selectionProfile: string | undefined;

function resetSelection() {
  selectionProfile = profile().id;
  openId = null;
  compareIds = null;
  picked = [];
}

function analysisOf(m: JourneyMeta, log: JourneyLog): JourneyAnalysis {
  return analyze(log, {
    diesel: isDieselFuel(m.fuel),
    avgKmPerL: usualKmPerL(drivesOf(m.profileId), fuelGroup(m)),
  });
}

function kv(rows: Row[]): HTMLElement {
  return h(
    "dl",
    { class: "kv" },
    rows.flatMap(([k, v, help]) => [h("dt", null, k, help ? " " : "", help ? infoTip(help) : ""), h("dd", null, v)]),
  );
}

/**
 * The car a recording file belongs to, before it becomes a trip: never the
 * demo's, the profile of the VIN saved in the file, or (no VIN in the file)
 * the active car once the person confirms it. Null: not imported.
 */
export function importOwner(session: Session) {
  return resolveImportOwner({ adapter: session.adapter, vin: session.vehicle?.vin });
}

export function mount(root: HTMLElement) {
  // Profile changes on other screens happen while our listener is detached.
  if (selectionProfile !== profile().id) resetSelection();
  const offs: (() => void)[] = [];
  const page = h("div", { class: "page journey" });
  root.append(page);
  let renderSeq = 0;
  const currentView = (seq: number, owner: string) => seq === renderSeq && page.isConnected && profile().id === owner;
  const settings = () => h("a", { class: "btn btn-secondary", href: "#/settings" }, t("nav.settings"));
  const nowBox = h("div");
  const mainBox = h("div", { class: "journey-main" });
  page.append(
    h("h1", null, t("journey.title")),
    h("p", null, t("journey.when")),
    h("p", { class: "muted lead" }, t("journey.intro")),
    section(t("journey.nowTitle"), nowBox),
    mainBox,
    driveHistorySection(offs),
  );

  // --- Trip in progress ------------------------------------------------------
  let liveEl: HTMLElement | null = null;
  const renderLive = () => {
    if (!liveEl || !active) return;
    const tot = activeTotals();
    if (!tot) return;
    let note = "";
    const rows: Row[] = [
      [t("journey.facts.running"), durationText(tot.runningS)],
      [t("journey.facts.distance"), distanceText(tot.distanceKm)],
    ];
    if (tot.fuelL !== undefined) {
      // The same rule as the finished trip: litres and cost only count as the
      // whole trip when the fuel flow was read almost all the time.
      const cover = fuelCoverage(tot.fuelReadS, tot.fuelDueS);
      rows.push([t("journey.facts.fuel"), coverageText(volumeText(tot.fuelL), cover)]);
      rows.push([t("journey.facts.economy"), economyText(tot.fuelKm >= 1 && tot.economyFuelL >= 0.05 ? tot.fuelKm / tot.economyFuelL : undefined)]);
      const c = active.meta.fuelRegion && cover !== "none" ? tripCost(tot.fuelL, active.meta.fuel, tot.ethanolPercent, prefs().fuelPrices, active.meta.fuelRegion) : undefined;
      if (c?.cost !== undefined) rows.push([t("journey.facts.cost"), coverageText(moneyText(c.cost, active.meta.fuelRegion), cover)]);
      note = coverageNote(tot.fuelReadS, tot.fuelDueS);
    }
    clear(liveEl);
    liveEl.append(kv(rows), note ? h("p", { class: "muted small", role: "status" }, note) : "");
  };

  // The numbers of the trip just ended, at the top: the full analysis is below the fold.
  let ended: { id: string; rows: Row[] } | null = null;
  const endedBox = () => ended && h(
    "div",
    { class: "journey-ended", role: "status" },
    h("h3", null, t("journey.endedTitle")),
    h("dl", { class: "kv" }, ended.rows.map(([k, v]) => h("div", null, h("dt", null, k), h("dd", null, v)))),
    h("p", { class: "muted small" }, t("journey.endedMore")),
  );

  const renderNow = () => {
    clear(nowBox);
    liveEl = null;
    const connected = state.connection === "connected";
    if (active) {
      if (!tripProfileMatches()) {
        nowBox.append(h("p", { class: "alert alert-warning", role: "status" }, t("journey.profilePaused")), settings());
        return;
      }
      const currentTrip = active;
      const since = new Date(active.meta.startedAt).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" });
      liveEl = h("div");
      const endBtn = button(t("journey.end"), async () => {
        if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
        if (active !== currentTrip || !tripProfileMatches()) return;
        const owner = currentTrip.meta.profileId;
        const result = await busy(endBtn, () => endJourney());
        if (!mainBox.isConnected || owner !== profile().id || (result && result.meta.profileId !== owner)) return;
        if (result !== undefined) ended = result && { id: result.meta.id, rows: endedRows(result.meta, analysisOf(result.meta, result.log)) };
        renderNow();
        if (result) {
          compareIds = null;
          openId = result.saved || result.expired ? result.meta.id : null;
        }
        if (result?.saved) {
          toast(t("journey.saved"), "ok");
        } else if (result?.expired) {
          toast(t("journey.recovered"), "info");
        } else if (result) {
          // Not on disk (storage full or blocked): show it from memory.
          toast(t("journey.storageFailed"), "error");
          ++renderSeq;
          renderAnalysis(result.meta, result.log, t("journey.storageFailed"));
          return focusAnalysisTitle(renderSeq, owner);
        } else if (result === null) toast(t("journey.tooShort"), "info");
        const shown = renderMain();
        const seq = renderSeq;
        await shown;
        // Only after the user's own "end": take them to the result, not on automatic updates.
        if (result?.saved) focusAnalysisTitle(seq, owner);
      }, "danger", { class: "btn btn-danger btn-lg" });
      nowBox.append(
        h("p", { class: "rec-text" }, t("journey.running", { since })),
        !canReadTrip()
            ? h("div", { class: "alert alert-warning" }, t("journey.waiting"), h("a", { class: "btn btn-secondary btn-sm", href: "#/connection" }, t("common.goToConnection")))
            : !state.polling ? h("p", { class: "muted" }, t("journey.paused")) : "",
        liveEl,
        endBtn,
        h("p", { class: "muted small" }, t("journey.runningHelp")),
      );
      renderLive();
      return;
    }
    if (recovery.loading || recovery.readFailed || recovery.pending.length || finalSavePending()) {
      nowBox.append(h("p", { class: "alert alert-warning", role: "status" },
        t(recovery.readFailed ? "journey.readFailed" : "journey.pending")));
      const recover = async (id?: string) => {
        await recoverJourneys(id);
        renderNow();
        await renderMain();
      };
      if (finalSavePending()) {
        const trip = pendingFinalJourney();
        if (trip) {
          nowBox.append(button(t("analysis.retrySave"), async () => {
            if (trip !== pendingFinalJourney() || !canImportVehicleData()) return;
            await retryFinalJourney();
            renderNow();
            await renderMain();
          }, "primary"), button(t("journey.analysisTitle"), () => {
            if (trip !== pendingFinalJourney()) return;
            ++renderSeq;
            renderAnalysis(trip.meta, trip.log, t("journey.storageFailed"));
          }, "secondary"));
        }
      } else {
        for (const m of recovery.pending) {
          const owner = prefs().profiles.find(p => p.id === m.profileId);
          const label = t("journey.recover", { name: owner?.name ?? m.profileId });
          const mine = m.profileId === profile().id;
          nowBox.append(button(mine ? label + " · " + journeyTitle(m, false) : label, () => recover(m.id),
            "secondary", { disabled: !mine || recovery.loading || !canImportVehicleData() }));
        }
        nowBox.append(button(t("journey.retry"), () => recover(), "secondary", { disabled: recovery.loading }));
      }
      nowBox.append(settings());
      return;
    }
    const startBtn = button(t("journey.start"), async () => {
      await busy(startBtn, () => startJourney());
      if (active) ended = null;
      renderNow();
    }, "primary", { class: "btn btn-primary btn-lg", disabled: !canReadTrip() || quickCheckRunning() });
    const checkBox = h("div");
    const lastCheck = quickCheckResult();
    if (lastCheck && !quickCheckRunning()) checkBox.append(checkView(lastCheck));
    const checkBtn = button(quickCheckRunning() ? t("journey.check.running") : t("journey.check.button"), () => startQuickCheck(),
      "secondary", { title: t("journey.check.help"), disabled: quickCheckRunning() || !connected || !!state.playback });
    nowBox.append(
      endedBox() ?? "",
      h("p", null, t("journey.startHelp")),
      isDemo() ? h("p", { class: "muted small" }, t("demoMode.journey")) : "",
      !isDemo() && state.connection === "connected" && notSaving()
        ? h("p", { class: "muted small" }, t(state.carSave === "off" ? "carSave.unsaved" : "carSave.pending")) : "",
      h("div", { class: "row wrap" }, startBtn, checkBtn),
      checkBox,
      !canReadTrip() && !notSaving() && !state.playback
        ? h("p", { class: "muted small" }, t("journey.needConnection"), " ", h("a", { href: "#/connection" }, t("common.goToConnection"))) : "",
      h("p", { class: "muted small" }, t("journey.laptopHelp")),
    );
  };

  // --- Saved trips and the analysis of one ------------------------------------
  let deleting: string | null = null;

  const importRecording = async (btn: HTMLButtonElement) => {
    if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
    const seq = renderSeq;
    const owner = profile().id;
    const allowed = () => currentView(seq, owner) && canImportVehicleData();
    const path = await pickRecording();
    if (!path || Array.isArray(path) || !allowed()) return;
    await busy(btn, async () => {
      const session = await api.loadSession(path);
      if (!allowed()) return;
      const p = await importOwner(session);
      if (!p || !allowed()) return;
      const s = validFuelSnapshot(session.fuel_snapshot) ? session.fuel_snapshot : undefined;
      const startedAt = session.started_at_unix_ms || Date.now();
      const meta: JourneyMeta = {
        id: `r${Date.now().toString(36)}`,
        profileId: p.id,
        name: path.split(/[\\/]/).pop()?.replace(/\.json$/i, "") ?? "",
        note: "",
        startedAt,
        fuel: s?.fuel ?? "auto",
        fuelOrigin: "recording",
        fuelRegion: s?.fuelRegion,
        fuelSnapshot: s,
        source: "recording",
        method: null,
        calibrated: false,
        distanceKm: 0,
        runningS: 0,
      };
      const fuelSources: NonNullable<JourneyLog["fuelSources"]> = [];
      const log = logFromFrames(session.frames, (v) => {
        const fuel = fuelReading(v, s);
        fuelSources.push(fuel?.method ?? null);
        return fuel?.lph;
      });
      log.fuelSources = fuelSources;
      if (log.rows.length < 30) {
        toast(t("journey.importEmpty"), "info");
        return;
      }
      meta.endedAt = startedAt + (log.rows.at(-1)?.[0] ?? 0) * 1000;
      setJourneyTotals(meta, log);
      if (!canImportVehicleData() || !prefs().profiles.some((owner) => owner.id === p.id && owner.vin === p.vin)) return;
      const result = await storeJourney(meta, log, { insertOnly: true, allowed });
      if (!allowed()) return;
      if (owner !== p.id) {
        if (result !== "saved") toast(t(result === "expired" ? "journey.temporary" : "journey.storageFailed"), "error");
        return;
      }
      if (result !== "saved") {
        openId = null;
        return renderAnalysis(meta, log, result === "expired" ? t("journey.temporary") : t("journey.storageFailed"));
      }
      openId = meta.id;
      await renderMain(meta, log);
    });
  };

  const renderList = async () => {
    const seq = ++renderSeq;
    const activeEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const focusId = activeEl && mainBox.contains(activeEl) ? (activeEl.closest<HTMLElement>("[data-focus-id]")?.dataset.focusId ?? null) : null;
    const scroller = mainBox.closest<HTMLElement>("#content");
    const pageScroll = scroller ? scroller.scrollTop : 0;
    const owner = profile().id;
    const listEntries = await listJourneys({ strict: true }).catch(() => null);
    if (!currentView(seq, owner)) return;
    if (!listEntries) {
      mainBox.replaceChildren(h("p", { class: "alert alert-warning" }, t("journey.readFailed")),
        button(t("journey.retry"), () => renderList(), "secondary"));
      return;
    }
    const mine = listEntries.filter(m => m.profileId === owner && !m.active);
    clear(mainBox);
    const canEdit = canImportVehicleData();
    const importBtn: HTMLButtonElement = button(t("journey.import"), () => importRecording(importBtn), "secondary", {
      "data-focus-id": "journey-import",
      disabled: !canEdit,
      title: canEdit ? undefined : t("carSave.importBlocked"),
    });
    const list = mine.length
      ? h(
          "ul",
          { class: "plain-list journey-list" },
          mine.map((m) =>
            h(
              "li",
              null,
              h("input", {
                type: "checkbox",
                "data-focus-id": `journey-pick:${m.id}`,
                checked: picked.includes(m.id),
                title: t("journey.compare.pick"),
                "aria-label": `${t("journey.compare.pick")}: ${journeyTitle(m)}`,
                onchange: (ev: Event) => {
                  const on_ = (ev.target as HTMLInputElement).checked;
                  picked = on_ ? [...picked.filter((x) => x !== m.id), m.id].slice(-2) : picked.filter((x) => x !== m.id);
                  void renderList();
                },
              }),
              h(
                "button",
                { type: "button", class: "linklike grow", onclick: () => ((openId = m.id), void renderMain()) },
                h("strong", null, journeyTitle(m)),
                h(
                  "span",
                  { class: "muted" },
                  ` · ${distanceText(m.distanceKm)} · ${durationText(m.runningS)}`,
                  (m.fuelKm ?? 0) >= 1 && (m.economyFuelL ?? 0) >= 0.05 ? ` · ${economyText(m.fuelKm! / m.economyFuelL!)}` : "",
                  m.recovery ? " · " + t("journey.recovered") : "",
                  m.source === "recording" ? ` · ${t("journey.recordingTag")}` : "",
                ),
              ),
              button(
                deleting === m.id ? t("history.deleteConfirm") : t("history.delete"),
                async (event) => {
                  if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
                  if (deleting !== m.id) {
                    deleting = m.id;
                    return renderList();
                  }
                  const allowed = () => currentView(seq, m.profileId) && canImportVehicleData();
                  if (!allowed()) return;
                  const removed = await busy(event.currentTarget as HTMLButtonElement, () => deleteJourney(m.id, m.profileId, m, allowed));
                  if (!allowed()) return;
                  if (removed === false) return toast(t("errors.journey_delete_failed"), "error");
                  if (!removed) return;
                  if (deleting === m.id) deleting = null;
                  if (ended?.id === m.id) {
                    ended = null;
                    renderNow();
                  }
                  await renderList();
                },
                deleting === m.id ? "danger" : "ghost",
                { "data-focus-id": `journey-del:${m.id}`, class: `btn btn-sm btn-${deleting === m.id ? "danger" : "ghost"}`, disabled: !canEdit, title: canEdit ? undefined : t("carSave.importBlocked") },
              ),
            ),
          ),
        )
      : h("p", { class: "muted" }, t("journey.listEmpty"));
    picked = picked.filter((id) => mine.some((m) => m.id === id));
    const compareBtn = button(t("journey.compare.button"), () => {
      compareIds = [picked[0], picked[1]];
      openId = null;
      void renderMain();
    }, "primary", { disabled: picked.length !== 2 });
    mainBox.append(
      section(
        t("journey.listTitle"),
        h("p", { class: "muted" }, t("journey.listIntro")),
        mine.length > 1 ? h("p", { class: "muted small" }, t("journey.compare.help")) : "",
        list,
        mine.length > 1 ? compareBtn : "",
        h("div", { class: "option" }, importBtn, h("p", { class: "muted small" }, t("journey.importHelp"))),
      ),
    );
    if (scroller) scroller.scrollTop = pageScroll;
    if (focusId) {
      const target = mainBox.querySelector<HTMLElement>(`[data-focus-id="${CSS.escape(focusId)}"]`)
        ?? mainBox.querySelector<HTMLElement>('[data-focus-id="journey-import"]');
      target?.focus({ preventScroll: true });
    }
  };

  const renderAnalysis = (m: JourneyMeta, fullLog: JourneyLog, temporary = "") => {
    const seq = renderSeq;
    const current = () => currentView(seq, m.profileId);
    const allowed = () => current() && canImportVehicleData();
    if (!current()) return;
    if (m.recovery) temporary = t("journey.recovered");
    clear(mainBox);
    const log = applyCuts(fullLog, m.cuts);
    const a = analysisOf(m, log);
    let edits: Promise<void> = Promise.resolve();
    let goingBack = false;
    const enqueue = (work: () => Promise<void>) => edits = queueJourneyEdit(work) ?? edits;
    const ownerAllowed = () => profile().id === m.profileId && canImportVehicleData();
    const saveMeta = async (key: "name" | "note", ev: Event) => {
      const input = ev.target as HTMLInputElement | HTMLTextAreaElement;
      if (temporary || !allowed()) {
        input.value = m[key];
        return toast(t("carSave.importBlocked"), "info");
      }
      const value = input.value;
      await enqueue(async () => {
        const draft = { ...m, [key]: value };
        const saved = ownerAllowed() && await saveJourney(draft, undefined, ownerAllowed).catch(() => false);
        if (!ownerAllowed()) return;
        if (saved) Object.assign(m, draft);
        else {
          if (input.value === value) input.value = m[key];
          toast(t("journey.editFailed"), "error");
        }
      });
    };
    const canEdit = canImportVehicleData();
    const nameIn = h("input", {
      type: "text",
      value: m.name,
      "data-journey-edit": "name",
      disabled: !!temporary || !canEdit,
      placeholder: t("journey.namePlaceholder"),
      "aria-label": t("journey.name"),
      onchange: (ev: Event) => saveMeta("name", ev),
    });
    const noteIn = h("textarea", {
      rows: 2,
      "data-journey-edit": "note",
      disabled: !!temporary || !canEdit,
      placeholder: t("journey.notePlaceholder"),
      "aria-label": t("journey.note"),
      onchange: (ev: Event) => saveMeta("note", ev),
    });
    noteIn.value = m.note;
    const when = `${new Date(m.startedAt).toLocaleString(getLang(), { dateStyle: "long", timeStyle: "short" })}${m.endedAt ? ` – ${new Date(m.endedAt).toLocaleTimeString(getLang(), { hour: "2-digit", minute: "2-digit" })}` : ""}`;

    const report = () => openReport(buildJourneyReportHtml(m, a, log, state.appVersion), "obd2-viagem", undefined, false, !canImportVehicleData(), undefined, current);
    const csv = async () => {
      const policy = exportPolicy();
      if (!allowed()) return toast(t("carSave.importBlocked"), "info");
      const path = await pickExport(`obd2-viagem-${timestampForFile()}.csv`);
      if (!path || !allowed()) return;
      await api.saveText(path, buildJourneyCsv(m, log), policy);
      if (allowed()) toast(t("common.saved", { path }), "ok");
    };
    const image = async () => {
      if (!allowed()) return toast(t("carSave.importBlocked"), "info");
      const c = cardLines(m, a);
      await copyCard(drawCard(c.title, c.lines, undefined, { started_at_unix_ms: m.startedAt }), "obd2-viagem", allowed);
    };
    const csvBtn: HTMLButtonElement = button(t("journey.csv.button"), () => {
      if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
      void busy(csvBtn, csv);
    }, "secondary", { title: canEdit ? t("journey.csv.help") : t("carSave.importBlocked"), disabled: !canEdit });
    const imageBtn: HTMLButtonElement = button(t("share.copy"), () => {
      if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
      void busy(imageBtn, image);
    }, "secondary", { title: canEdit ? t("share.help") : t("carSave.importBlocked"), disabled: !canEdit });

    const bands = bandRows(a);
    const head = ["", "time", "distance", "fuel", "economy"].map((c) => (c ? t(`journey.split.col.${c}`) : ""));
    const charts = chartNodes(log);
    const rows = h("div");
    const askNote = h("p", { class: "muted small" }, t("journey.setPrices"));
    const renderRows = () => {
      clear(rows);
      rows.append(kv(mainRows(m, a)));
      askNote.hidden = journeyCost(m, a)?.cost !== undefined;
    };
    renderRows();
    const cost = journeyCost(m, a);
    const region = m.fuelRegion ?? prefs().fuelRegion;
    // The missing price is asked right here. Only the numbers are drawn again
    // when it is saved, so the second field (flex) keeps the focus.
    const askPrice = cost && cost.cost === undefined
      ? [
          askNote,
          h("div", { class: "row wrap" }, missingPrices(m.fuel, region).map((id) => fuelPriceField(id, region, renderRows))),
        ]
      : "";
    mainBox.append(
      h(
        "section",
        { class: "card" },
        h(
          "div",
          { class: "page-head" },
          h("h2", { tabindex: "-1", "data-focus-id": "journey-analysis-title" }, t("journey.analysisTitle")),
          button(t("journey.back"), async () => {
            goingBack = true;
            await edits;
            if (current()) { openId = null; await renderMain(); }
          }, "ghost"),
        ),
        temporary ? h("p", { class: "alert alert-warning", role: "status" }, temporary) : "",
        h("p", { class: "muted" }, [m.name.trim(), when].filter(Boolean).join(" · ")),
        trustNotes(m, a).map((n) => h("div", { class: "alert alert-warning" }, n)),
        m.cuts?.length ? h("div", { class: "alert" }, t("journey.trim.active", { n: m.cuts.length })) : "",
        h("div", { class: "row wrap journey-actions" },
          button(t("journey.report"), report, "primary", { title: t("journey.reportHelp") }),
          csvBtn,
          imageBtn,
        ),
      ),
      h(
        "div",
        { class: "two-col" },
        section(
          t("journey.mainTitle"),
          rows,
          askPrice,
          // How much of the trip the numbers really cover.
          a.gapS >= 60 ? h("p", { class: "muted small" }, t("journey.gapNote", { min: Math.round(a.gapS / 60) })) : "",
        ),
        section(
          t("journey.tipsTitle"),
          a.tips.length
            ? h("ul", { class: "journey-tips" }, a.tips.map((x) => h("li", { class: `tip-${x.level}` }, tipText(x))))
            : h("p", { class: "muted" }, t("journey.noTips")),
        ),
      ),
      section(
        t("journey.splitTitle"),
        h("p", { class: "muted small" }, t("journey.splitHelp")),
        h(
          "div",
          { class: "table-wrap" },
          h(
            "table",
            { class: "table" },
            h("thead", null, h("tr", null, head.map((c) => h("th", null, c)))),
            h("tbody", null, splitRows(a).map((r) => h("tr", null, h("th", null, r[0]), r.slice(1).map((c) => h("td", null, c))))),
          ),
        ),
      ),
      bands.length
        ? section(
            t("journey.bandsTitle"),
            h("p", { class: "muted small" }, t("journey.bandsHelp", { kmh: 10 })),
            h(
              "div",
              { class: "journey-bands" },
              bands.map((b) =>
                h(
                  "div",
                  { class: `journey-band${b.best ? " best" : ""}` },
                  h("span", { class: "journey-band-label" }, b.label),
                  h("span", { class: "journey-band-bar" }, h("span", { style: `width:${Math.round(b.share * 100)}%` })),
                  h("strong", null, b.economy),
                  h("span", { class: "muted small" }, b.distance),
                ),
              ),
            ),
          )
        : "",
      h("div", { class: "two-col" }, section(t("journey.drivingTitle"), kv(drivingRows(a))), section(t("journey.engineTitle"), kv(engineRows(a)))),
      charts.length ? section(t("journey.chartsTitle"), h("div", { class: "journey-charts" }, charts)) : "",
      temporary ? "" : trimSection(m, fullLog, enqueue, () => goingBack),
      section(
        t("journey.identifyTitle"),
        h("div", { class: "row" }, h("label", { class: "field grow" }, h("span", null, t("journey.name")), nameIn)),
        h("label", { class: "field" }, h("span", null, t("journey.note")), noteIn),
      ),
      h("p", { class: "muted small" }, t("journey.reportNote")),
    );
  };

  /** "Cortar a viagem": keep only a stretch, or take a part out (a stop at the pump). */
  const trimSection = (m: JourneyMeta, fullLog: JourneyLog, enqueue: (work: () => Promise<void>) => Promise<void>, leaving: () => boolean): HTMLElement => {
    const end = fullLog.rows[fullLog.rows.length - 1]?.[0] ?? 0;
    let from = 0;
    let to = end;
    const sp = seriesOf(fullLog, "speed");
    const speeds = sp.v.map((x) => displayValue("speed", x));
    const title = `${pidText("speed").name} (${unitOf("speed")})`;
    const chart = h("div", { class: "journey-charts" });
    const label = h("p", { class: "mono" });
    const draw = () => {
      const shades: { from: number; to: number; kind: "cut" | "sel" }[] = (m.cuts ?? []).map(([a, b]) => ({ from: a, to: b, kind: "cut" }));
      // Highlight only once a stretch is chosen (the whole trip is the default).
      if (from > 0 || to < end) shades.push({ from, to, kind: "sel" });
      chart.replaceChildren(seriesSvgNode(title, sp.t, speeds, end, [], false, shades));
      label.textContent = t("journey.trim.selection", { from: clock(from), to: clock(to), len: clock(to - from) });
    };
    const slider = (value: number, set: (v: number) => number, name: string) =>
      h("label", { class: "field grow" }, h("span", null, name), h("input", {
        type: "range", min: "0", max: String(Math.ceil(end)), step: "1", value: String(value),
        oninput: (ev: Event) => {
          const input = ev.target as HTMLInputElement;
          input.value = String(set(Number(input.value)));
          draw();
        },
      }));
    const fromIn = slider(0, (v) => (from = Math.max(0, Math.min(v, to - 10))), t("journey.trim.from"));
    const toIn = slider(end, (v) => (to = Math.min(end, Math.max(v, from + 10))), t("journey.trim.to"));
    const apply = async (cuts: Cut[] | undefined) => {
      if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
      const seq = renderSeq;
      const allowed = () => currentView(seq, m.profileId) && canImportVehicleData();
      if (!allowed()) return;
      const l = applyCuts(fullLog, cuts);
      if (l.rows.length < 30) return toast(t("journey.trim.tooShort"), "info");
      await enqueue(async () => {
        if (!allowed()) return;
        const draft = { ...m, cuts };
        setJourneyTotals(draft, l);
        const saved = await saveJourney(draft, undefined, allowed).catch(() => false);
        if (!allowed()) return;
        if (!saved) return toast(t("journey.editFailed"), "error");
        Object.assign(m, draft);
        if (leaving()) return;
        ++renderSeq;
        renderAnalysis(draft, fullLog);
      });
    };
    draw();
    return h(
      "details",
      { class: "card journey-trim", open: !!m.cuts?.length },
      h("summary", null, h("strong", null, t("journey.trim.title"))),
      h("p", { class: "muted small" }, t("journey.trim.help")),
      chart,
      h("div", { class: "row" }, fromIn, toIn),
      label,
      h(
        "div",
        { class: "row wrap" },
        button(t("journey.trim.keep"), () => apply([...(m.cuts ?? []), ...keepOnly(from, to, end)]), "primary", { disabled: !canImportVehicleData(), title: canImportVehicleData() ? undefined : t("carSave.importBlocked") }),
        button(t("journey.trim.remove"), () => apply([...(m.cuts ?? []), [from, to]]), "secondary", { disabled: !canImportVehicleData(), title: canImportVehicleData() ? undefined : t("carSave.importBlocked") }),
        m.cuts?.length ? button(t("journey.trim.undo"), () => apply(undefined), "ghost", { disabled: !canImportVehicleData(), title: canImportVehicleData() ? undefined : t("carSave.importBlocked") }) : "",
      ),
    );
  };

  const compareValue = (r: CompareRow, x: number | undefined, meta: JourneyMeta): string => {
    if (x === undefined) return "—";
    switch (r.kind) {
      case "economy":
        return economyText(x);
      case "km":
        return distanceText(x);
      case "L":
        return volumeText(x);
      case "share":
        return `${fmtNum(x * 100, 0)}%`;
      case "time":
        return durationText(x);
      case "count":
        return fmtNum(x, 1);
      case "speed":
        return `${fmtValue("speed", x)} ${unitOf("speed")}`;
      case "trim":
        return `${x > 0 ? "+" : ""}${fmtNum(x, 1)}%`;
      case "money":
        return moneyText(x, meta.fuelRegion);
    }
  };

  const renderCompare = (ma: JourneyMeta, la: JourneyLog, mb: JourneyMeta, lb: JourneyLog) => {
    clear(mainBox);
    const a = analysisOf(ma, applyCuts(la, ma.cuts));
    const b = analysisOf(mb, applyCuts(lb, mb.cuts));
    const rows = compare(a, b, journeyCost(ma, a)?.cost, journeyCost(mb, b)?.cost);
    const name = (m: JourneyMeta, k: string) => h("span", null, h("span", { class: "badge" }, k), " ", journeyTitle(m));
    const verdict = (r: CompareRow) => {
      if (r.kind === "money" && (ma.fuelRegion ?? prefs().fuelRegion) !== (mb.fuelRegion ?? prefs().fuelRegion)) {
        return h("span", { class: "muted" }, "—");
      }
      const w = winner(r);
      if (!w) return h("span", { class: "muted" }, "—");
      const pct = advantage(r);
      const who = w.toUpperCase();
      return h("span", { class: "ok-text" }, pct === undefined ? t("journey.compare.betterShort", { who }) : t("journey.compare.better", { who, pct: Math.round(pct) }));
    };
    const withCoverage = (value: string, measured: number | undefined, coverage: number | undefined) => {
      if (measured === undefined) return value;
      const detail = coverage === undefined
        ? t("journey.compare.coverageUnknown")
        : t(coverage < COMPLETE_SHARE ? "journey.compare.coveragePartial" : "journey.compare.coverage", { pct: fmtNum(coverage * 100, 0) });
      return [value, h("div", { class: "muted small" }, detail)];
    };
    const cell = (r: CompareRow, side: "a" | "b") => {
      const value = compareValue(r, r[side], side === "a" ? ma : mb);
      return r.coverage ? withCoverage(value, r[side], r.coverage[side]) : value;
    };
    // Economy per speed band, both trips.
    const froms = [...new Set([...a.bands, ...b.bands].filter((x) => x.kmPerL !== undefined).map((x) => x.from))].sort((x, y) => x - y);
    const bandOf = (x: JourneyAnalysis, f: number) => {
      const band = x.bands.find((z) => z.from === f);
      return withCoverage(economyText(band?.kmPerL), band?.kmPerL, fuelCoverageShare(band?.fuelTimeS, band?.timeS));
    };
    mainBox.append(
      h(
        "section",
        { class: "card" },
        h(
          "div",
          { class: "page-head" },
          h("h2", null, t("journey.compare.title")),
          button(t("journey.back"), () => ((compareIds = null), void renderMain()), "ghost"),
        ),
        h("p", null, name(ma, "A")),
        h("p", null, name(mb, "B")),
        h("p", { class: "muted small" }, t("journey.compare.intro")),
        h(
          "div",
          { class: "table-wrap" },
          h(
            "table",
            { class: "table" },
            h("thead", null, h("tr", null, h("th", null, ""), h("th", null, "A"), h("th", null, "B"), h("th", null, t("journey.compare.result")))),
            h(
              "tbody",
              null,
              rows.map((r) => h("tr", null, h("th", null, t(`journey.compare.rows.${r.id}`)), h("td", null, cell(r, "a")), h("td", null, cell(r, "b")), h("td", null, verdict(r)))),
            ),
          ),
        ),
      ),
      froms.length
        ? section(
            t("journey.bandsTitle"),
            h("p", { class: "muted small" }, t("journey.compare.bandsHelp")),
            h(
              "div",
              { class: "table-wrap" },
              h(
                "table",
                { class: "table" },
                h("thead", null, h("tr", null, h("th", null, ""), h("th", null, `A (${consumption(1)[1]})`), h("th", null, `B (${consumption(1)[1]})`))),
                h(
                  "tbody",
                  null,
                  froms.map((f) => {
                    const band = a.bands.find((z) => z.from === f) ?? b.bands.find((z) => z.from === f)!;
                    return h(
                      "tr",
                      null,
                      h("th", null, band.to === null ? t("journey.bandTop", { from: f }) : t("journey.band", { from: f, to: band.to })),
                      h("td", null, bandOf(a, f)),
                      h("td", null, bandOf(b, f)),
                    );
                  }),
                ),
              ),
            ),
          )
        : "",
    );
  };

  /** Moves focus (and the view) to the analysis title, unless something newer was drawn or the user moved on. */
  function focusAnalysisTitle(seq: number, owner: string) {
    if (seq !== renderSeq || !mainBox.isConnected || owner !== profile().id) return;
    if (document.querySelector("dialog[open]")) return;
    const current = document.activeElement;
    if (current && current !== document.body && !mainBox.contains(current) && !nowBox.contains(current)) return;
    mainBox.querySelector<HTMLElement>("[data-focus-id='journey-analysis-title']")?.focus({ preventScroll: true });
    // The numbers are at the top; the analysis with the focus starts right below.
    page.querySelector("section")?.scrollIntoView({ block: "start" });
  }
  async function renderMain(meta?: JourneyMeta, log?: JourneyLog) {
    const seq = ++renderSeq;
    const owner = profile().id;
    const current = () => currentView(seq, owner);
    const read = (m: JourneyMeta) => loadLog(m.id, { strict: true, expected: m });
    try {
      if (compareIds || openId && (!meta || !log)) {
        const all = (await listJourneys({ strict: true })).filter(m => m.profileId === owner && !m.active);
        if (!current()) return;
        if (compareIds) {
          const [ma, mb] = compareIds.map(id => all.find(m => m.id === id));
          if (ma && mb) {
            const [la, lb] = await Promise.all([read(ma), read(mb)]);
            if (!current()) return;
            if (la && lb) return renderCompare(ma, la, mb, lb);
          }
          compareIds = null;
        }
        if (openId) {
          const m = all.find(m => m.id === openId);
          const l = m && await read(m);
          if (!current()) return;
          if (m && l) return renderAnalysis(m, l);
          openId = null;
        }
        toast(t("journey.readFailed"), "error");
      }
    } catch {
      if (!current()) return;
      resetSelection();
      toast(t("journey.readFailed"), "error");
    }
    if (!current()) return;
    if (meta && log) return renderAnalysis(meta, log);
    return renderList();
  }

  renderNow();
  void renderMain();
  let lastLive = 0;
  offs.push(
    on("connection", () => {
      if (!quickCheckRunning()) renderNow();
    }),
    on("car-save", () => {
      if (!quickCheckRunning()) renderNow();
      void renderMain();
    }),
    on("quick-check", () => renderNow()),
    on("journey", () => {
      if (!active || !liveEl) return renderNow();
      const now = Date.now();
      if (now - lastLive >= 2000) {
        lastLive = now;
        renderLive();
      }
    }),
    on("profile", () => {
      resetSelection();
      deleting = null;
      ended = null;
      clear(mainBox);
      renderNow();
      void renderMain();
    }),
  );
  return () => { ++renderSeq; offs.forEach((f) => f()); };
}
