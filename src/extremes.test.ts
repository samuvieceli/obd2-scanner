import { expect, it } from "vitest";
import { addExtreme, copyExtremes, emptyExtremes, extremeOf } from "./extremes";

it("ignores engine-stopped readings once the engine has run", () => {
  const x = emptyExtremes();
  addExtreme(x, "map", 98, 0); // key on, engine off: outside air pressure
  addExtreme(x, "map", 35, 800);
  addExtreme(x, "map", 60, 2500);
  expect(extremeOf(x, "map")).toEqual([35, 60]);
});

it("shows the stopped readings when the engine never ran", () => {
  const x = emptyExtremes();
  addExtreme(x, "coolant_temp", 25, 0);
  addExtreme(x, "coolant_temp", 26, 0);
  expect(extremeOf(x, "coolant_temp")).toEqual([25, 26]);
});

it("counts readings without engine speed as running", () => {
  const x = emptyExtremes();
  addExtreme(x, "speed", 40, undefined);
  expect(extremeOf(x, "speed")).toEqual([40, 40]);
});

it("copies without sharing the ranges", () => {
  const x = emptyExtremes();
  addExtreme(x, "rpm", 800, 800);
  const c = copyExtremes(x);
  addExtreme(x, "rpm", 3000, 3000);
  expect(extremeOf(c, "rpm")).toEqual([800, 800]);
});
