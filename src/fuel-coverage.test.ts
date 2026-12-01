import { describe, expect, it } from "vitest";
import { COMPLETE_SHARE, fuelCoverage, fuelCoverageShare, MIN_SHARE } from "./fuel-coverage";

describe("fuel reading coverage", () => {
  it("calls the totals whole when the flow was read almost all the time", () => {
    expect(fuelCoverage(600, 600)).toBe("complete");
    expect(fuelCoverage(600 * COMPLETE_SHARE, 600)).toBe("complete");
  });

  it("calls them partial when part of the engine-on time has no reading", () => {
    // The trip computer was switched on halfway.
    expect(fuelCoverage(300, 600)).toBe("partial");
    expect(fuelCoverage(600 * MIN_SHARE, 600)).toBe("partial");
    expect(fuelCoverage(600 * COMPLETE_SHARE - 1, 600)).toBe("partial");
  });

  it("hides the totals when almost nothing was read", () => {
    expect(fuelCoverage(0, 600)).toBe("none");
    expect(fuelCoverage(60, 600)).toBe("none");
  });

  it("does not judge a very short stretch, nor an old record without the times", () => {
    expect(fuelCoverage(0, 5)).toBe("complete");
    expect(fuelCoverage(undefined, 600)).toBe("unknown");
    expect(fuelCoverage(300, undefined)).toBe("unknown");
    expect(fuelCoverage(Number.NaN, 600)).toBe("unknown");
  });

  it("gives the share of time read, or nothing when unknown", () => {
    expect(fuelCoverageShare(150, 600)).toBe(0.25);
    expect(fuelCoverageShare(700, 600)).toBe(1);
    expect(fuelCoverageShare(0, 0)).toBeUndefined();
    expect(fuelCoverageShare(undefined, 600)).toBeUndefined();
  });
});
