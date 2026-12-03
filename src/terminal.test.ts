import { describe, expect, it } from "vitest";
import { explain } from "./views/terminal";

describe("explicação das respostas do terminal", () => {
  it("reconhece as respostas comuns do adaptador", () => {
    expect(explain("NO DATA")).toBe("noData");
    expect(explain("UNABLE TO CONNECT")).toBe("unableToConnect");
    expect(explain("BUS INIT: ...ERROR")).toBe("busInit");
    expect(explain("?")).toBe("unknown");
  });
  it("não explica respostas normais", () => {
    expect(explain("41 0C 1A F8")).toBeNull();
    expect(explain("")).toBeNull();
    expect(explain("ELM327 v2.3")).toBeNull();
  });
});
