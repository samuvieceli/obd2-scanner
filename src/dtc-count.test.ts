import { describe, expect, it } from "vitest";
import { codeCountText, countCodes, totalCodes } from "./dtc-count";
import { setLang } from "./i18n";

const read = (stored: string[], pending: string[] = [], permanent: string[] = []) => {
  const list = (codes: string[]) => codes.map((code) => ({ code }));
  return { stored: list(stored), pending: list(pending), permanent: list(permanent) };
};

describe("trouble code count", () => {
  it("counts a code once when it is stored, pending and permanent", () => {
    const codes = read(["P0301", "P0420"], ["P0171", "P0301"], ["P0420"]);
    expect(countCodes(codes)).toEqual({ confirmed: 2, permanent: 0, pending: 1 });
    expect(totalCodes(codes)).toBe(3);
  });

  it("keeps a code that is only permanent apart from the confirmed ones, even when it is also pending", () => {
    expect(countCodes(read([], ["P0420"], ["P0420"]))).toEqual({ confirmed: 0, permanent: 1, pending: 0 });
  });

  it("joins the start and end reads: a pending code that got confirmed is not counted twice", () => {
    expect(countCodes(read([], ["P0301"]), read(["P0301"], ["P0171"]))).toEqual({ confirmed: 1, permanent: 0, pending: 1 });
  });

  it("counts nothing without codes or reads", () => {
    expect(countCodes(read([]))).toEqual({ confirmed: 0, permanent: 0, pending: 0 });
    expect(countCodes()).toEqual({ confirmed: 0, permanent: 0, pending: 0 });
  });

  it("names only the lists that have codes, like the Trouble codes screen", () => {
    setLang("pt-BR");
    expect(codeCountText({ confirmed: 3, permanent: 1, pending: 1 })).toBe("3 confirmados, 1 permanente e 1 pendente");
    expect(codeCountText({ confirmed: 0, permanent: 1, pending: 0 })).toBe("1 permanente");
    setLang("en-US");
    expect(codeCountText({ confirmed: 1, permanent: 0, pending: 2 })).toBe("1 confirmed and 2 pending");
  });
});
