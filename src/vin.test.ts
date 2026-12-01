import { describe, expect, it } from "vitest";
import { vehicleChange } from "./vin";

const A = "9BGKS48U0NG000001";
const B = "9BGKS48U0NG000002";

describe("vehicleChange", () => {
  it("tells the same car, another car, a first identification and no answer", () => {
    expect(vehicleChange(A, A.toLowerCase())).toBe("same");
    expect(vehicleChange(A, B)).toBe("changed");
    expect(vehicleChange(null, B)).toBe("identified");
    expect(vehicleChange(A, null)).toBe("unknown");
    expect(vehicleChange(A, "00000000000000000")).toBe("unknown");
    expect(vehicleChange(null, null)).toBe("unknown");
  });
});
