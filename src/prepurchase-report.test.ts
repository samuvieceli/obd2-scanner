import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { setLang } from "./i18n";
import { setExportPrivacy } from "./privacy";
import { evaluate, overall, type SavedCheck } from "./prepurchase";
import { buildPrepurchaseHtml, itemText } from "./views/prepurchase-report";

describe("pre-purchase report", () => {
  beforeEach(() => setLang("en-US"));
  afterEach(() => setExportPrivacy("private"));

  it("shows the light, the items and escapes what the user typed", () => {
    const items = evaluate({ dtcs: { stored: [], pending: [], permanent: [{ code: "P0420", description: "Catalisador", system: "", generic: true, known: true, brand: null, translated: true }] } });
    const check: SavedCheck = { id: "1", at: 0, name: "<b>Gol</b>", light: overall(items), items, dtcText: { P0420: "Catalisador" } };
    check.dtcText = { P0420: "Catalisador <b>Gol</b> 9BWAB45UXRT000123" };
    const safe = buildPrepurchaseHtml(check);
    expect(safe).toContain("P0420 — Catalisador");
    expect(safe).not.toContain("Gol");
    expect(safe).not.toContain("9BWAB45UXRT000123");
    setExportPrivacy("full");
    const html = buildPrepurchaseHtml(check, "1.0.0");
    expect(html).toContain("&lt;b&gt;Gol&lt;/b&gt;");
    expect(html).not.toContain("<b>Gol</b>");
    expect(html).toContain("P0420 — Catalisador");
    expect(html).not.toMatch(/prepurchase\.items\./);
  });

  it("omits the nickname and every VIN from the private report while keeping the diagnostic results", () => {
    const docVin = "9BWAB45UXRT000123";
    const ecuVin = "9BWAB45UXRT000456";
    const otherVin = "9BWAB45UXRT000789";
    const items = evaluate({
      docVin,
      ecuVin,
      units: [
        { address: "7E8", role: "engine", vin: ecuVin },
        { address: "7E9", role: "transmission", vin: otherVin },
      ],
    });
    const check: SavedCheck = {
      id: "1", at: 0, name: "Inspection ABC1D23", vin: docVin, light: overall(items), items,
    };

    const privateHtml = buildPrepurchaseHtml(check);
    for (const sensitive of [check.name, docVin, ecuVin, otherVin]) {
      expect(privateHtml).not.toContain(sensitive);
    }
    expect(privateHtml).toContain("The engine computer&#39;s VIN differs from the document.");
    expect(privateHtml).toContain("1 of 2 units store another VIN");
    expect(privateHtml).toContain("Check that the VIN you entered matches the document.");
    expect(itemText(items.find((i) => i.id === "vin_match")!)).toContain("Check that the VIN you entered matches the document.");
    expect(privateHtml).not.toMatch(/\{(?:vin|doc|ecu)\}/);

    setExportPrivacy("full");
    const fullHtml = buildPrepurchaseHtml(check);
    for (const sensitive of [check.name, docVin, ecuVin, otherVin]) {
      expect(fullHtml).toContain(sensitive);
    }
  });

  it("keeps the matching VIN result without exposing the VIN in a private report", () => {
    const vin = "9BWAB45UXRT000123";
    const items = evaluate({ docVin: vin, ecuVin: vin });
    const check: SavedCheck = { id: "1", at: 0, name: "", light: overall(items), items };
    const html = buildPrepurchaseHtml(check);
    expect(html).not.toContain(vin);
    expect(html).toContain("The engine computer&#39;s VIN matches the document.");
  });

  it("shows the coolant before the start in the user's unit (82 °C in °F)", () => {
    const warm = evaluate({ startCoolant: 82 }).find((i) => i.id === "cold_start")!;
    expect(itemText(warm)).toMatch(/^180 °F/);
  });
});
