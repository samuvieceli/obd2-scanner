import { describe, expect, it } from "vitest";
import type { TestResult } from "./api";
import { mode06Margin } from "./mode06";

const base: TestResult = {
  mid: 1, tid: 1, uas_id: 0x0a, value: 450, min: 300, max: 600, unit: "mV", scaled: true,
  passed: true, completed: true, min_open: false, max_open: false, group: "o2_sensor", index: 1, test: null,
};

describe("Mode 06 margin", () => {
  it("places the value between two real limits and flags a pass close to either one", () => {
    expect(mode06Margin(base)).toEqual({ position: 0.5, near: false });
    expect(mode06Margin({ ...base, value: 590 })?.near).toBe(true);
    expect(mode06Margin({ ...base, value: 310 })?.near).toBe(true);
    expect(mode06Margin({ ...base, value: 340 })?.near).toBe(false);
  });

  it("does not call a misfire count of zero close to its open floor", () => {
    const misfire = { ...base, uas_id: 0x24, value: 0, min: 0, max: 10, min_open: true, group: "misfire_cyl" };
    expect(mode06Margin(misfire)).toEqual({ position: 0, near: false });
    expect(mode06Margin({ ...misfire, value: 9.5 })?.near).toBe(true);
  });

  it("has no bar for a lower limit only, but still flags a value just above it", () => {
    const catalyst = { ...base, uas_id: 0x01, value: 40, min: 20, max: 65535, max_open: true, group: "catalyst" };
    expect(mode06Margin(catalyst)).toEqual({ position: undefined, near: false });
    expect(mode06Margin({ ...catalyst, value: 21 })).toEqual({ position: undefined, near: true });
  });

  it("handles the cases from the second AI review (signed open floor, limit of zero, exactly 10%)", () => {
    // Signed: open minimum -32768, upper limit 100. A value of 0 is far from 100.
    const signedUpper = { ...base, uas_id: 0x81, value: 0, min: -32768, max: 100, min_open: true };
    expect(mode06Margin(signedUpper)).toEqual({ position: 0, near: false });
    expect(mode06Margin({ ...signedUpper, value: 95 })?.near).toBe(true);
    expect(mode06Margin({ ...signedUpper, value: -5 })).toEqual({ position: undefined, near: false });
    // Real minimum 0 with an open maximum: a pass exactly on the limit is near.
    const zeroFloor = { ...base, uas_id: 0x81, value: 0, min: 0, max: 32767, max_open: true };
    expect(mode06Margin(zeroFloor)?.near).toBe(true);
    expect(mode06Margin({ ...zeroFloor, value: 1 })?.near).toBe(false);
    // Range 10..110: exactly 10% from either end is not near; just inside is.
    const band = { ...base, value: 100, min: 10, max: 110 };
    expect(mode06Margin(band)?.near).toBe(false);
    expect(mode06Margin({ ...band, value: 20 })?.near).toBe(false);
    expect(mode06Margin({ ...band, value: 100.5 })?.near).toBe(true);
    expect(mode06Margin({ ...band, value: 19.5 })?.near).toBe(true);
  });

  it("never flags a failed, unfinished, limitless or older test", () => {
    expect(mode06Margin({ ...base, value: 610, passed: false })).toEqual({ position: 1, near: false });
    expect(mode06Margin({ ...base, completed: false })).toBeNull();
    expect(mode06Margin({ ...base, min_open: true, max_open: true })).toBeNull();
    expect(mode06Margin({ ...base, min: 5, max: 5, value: 5 })).toBeNull();
    const legacy = { ...base, value: 595, min_open: undefined, max_open: undefined };
    expect(mode06Margin(legacy)).toEqual({ position: expect.closeTo(0.983, 3), near: false });
  });
});
