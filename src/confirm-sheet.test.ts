import { afterEach, describe, expect, it, vi } from "vitest";

class FakeNode {
  tag: string;
  children: FakeNode[] = [];
  listeners = new Map<string, ((ev?: unknown) => void)[]>();
  textContent = "";
  className = "";
  type = "";
  removed = false;
  closed = false;
  shownModal = false;
  focused = false;
  attributes: Record<string, string> = {};
  constructor(tag: string) {
    this.tag = tag;
  }
  setAttribute(k: string, v: string) {
    this.attributes[k] = v;
  }
  addEventListener(type: string, fn: (ev?: unknown) => void) {
    const list = this.listeners.get(type) ?? [];
    list.push(fn);
    this.listeners.set(type, list);
  }
  append(...items: unknown[]) {
    for (const item of items.flat()) {
      if (item instanceof FakeNode) {
        this.children.push(item);
        if (item.textContent) this.textContent += item.textContent;
      } else if (typeof item === "string" || typeof item === "number") {
        this.textContent += String(item);
      }
    }
  }
  showModal() {
    this.shownModal = true;
  }
  close() {
    this.closed = true;
  }
  remove() {
    this.removed = true;
  }
  focus() {
    this.focused = true;
  }
  click() {
    for (const fn of this.listeners.get("click") ?? []) fn({});
  }
  triggerCancel() {
    const ev = { preventDefault: vi.fn() };
    for (const fn of this.listeners.get("cancel") ?? []) fn(ev);
  }
}

function findButtons(node: FakeNode, out: FakeNode[] = []): FakeNode[] {
  if (node.tag === "button") out.push(node);
  for (const child of node.children) findButtons(child, out);
  return out;
}

describe("confirmSheet", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  async function mountFakeDom() {
    const body = new FakeNode("body");
    vi.stubGlobal("Node", FakeNode);
    vi.stubGlobal("document", {
      body,
      createElement: (tag: string) => new FakeNode(tag),
      createTextNode: (text: string) => {
        const n = new FakeNode("#text");
        n.textContent = text;
        return n;
      },
    });
    const { confirmSheet } = await import("./ui");
    return { body, confirmSheet };
  }

  it("resolves true when OK button is clicked and cleans up dialog", async () => {
    const { body, confirmSheet } = await mountFakeDom();
    const pending = confirmSheet("Apagar?", { title: "Confirmar", okLabel: "Apagar", cancelLabel: "Cancelar", kind: "warning" });
    const dialog = body.children[0];
    expect(dialog.shownModal).toBe(true);
    const buttons = findButtons(dialog);
    expect(buttons.map((b) => b.textContent)).toEqual(["Apagar", "Cancelar"]);
    // Warning dialogs focus Cancel by default for safety.
    expect(buttons[1].focused).toBe(true);
    buttons[0].click();
    await expect(pending).resolves.toBe(true);
    expect(dialog.closed).toBe(true);
    expect(dialog.removed).toBe(true);
  });

  it("resolves false on Cancel click and Escape cancel event", async () => {
    const { body, confirmSheet } = await mountFakeDom();
    const p1 = confirmSheet("Prosseguir?", { okLabel: "Sim", cancelLabel: "Não" });
    const d1 = body.children[0];
    expect(findButtons(d1)[0].focused).toBe(true);
    findButtons(d1)[1].click();
    await expect(p1).resolves.toBe(false);

    const p2 = confirmSheet("Cancelar com Esc?");
    const d2 = body.children[1];
    d2.triggerCancel();
    await expect(p2).resolves.toBe(false);
    expect(d2.removed).toBe(true);
  });
});
