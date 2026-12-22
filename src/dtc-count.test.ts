import { describe, expect, it } from "vitest";
import { countCodes, totalCodes } from "./dtc-count";

const read = (stored: string[], pending: string[] = [], permanent: string[] = []) => {
  const list = (codes: string[]) => codes.map((code) => ({ code }));
  return { stored: list(stored), pending: list(pending), permanent: list(permanent) };
};

describe("trouble code count", () => {
  it("counts a code once when it is stored, pending and permanent", () => {
    const codes = read(["P0301", "P0420"], ["P0171", "P0301"], ["P0420"]);
    expect(countCodes(codes)).toEqual({ confirmed: 2, pending: 1 });
    expect(totalCodes(codes)).toBe(3);
  });

  it("counts a permanent code alone as confirmed", () => {
    expect(countCodes(read([], [], ["P0420"]))).toEqual({ confirmed: 1, pending: 0 });
  });

  it("joins the start and end reads: a pending code that got confirmed is not counted twice", () => {
    expect(countCodes(read([], ["P0301"]), read(["P0301"], ["P0171"]))).toEqual({ confirmed: 1, pending: 1 });
  });

  it("counts nothing without codes or reads", () => {
    expect(countCodes(read([]))).toEqual({ confirmed: 0, pending: 0 });
    expect(countCodes()).toEqual({ confirmed: 0, pending: 0 });
  });
});
