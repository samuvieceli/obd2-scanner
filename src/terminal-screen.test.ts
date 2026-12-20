// @vitest-environment happy-dom
import { expect, it, vi } from "vitest";
import { api } from "./api";
import { state, emit } from "./store";
import { t } from "./i18n";
import { mount } from "./views/terminal";

function reply() {
  let resolve!: (value: string) => void;
  const promise = new Promise<string>((done) => { resolve = done; });
  return { promise, resolve };
}

it("serializes shortcuts and Enter across navigation and rejects late replies", async () => {
  state.connection = "connected";
  const first = reply();
  const second = reply();
  const send = vi.spyOn(api, "sendRaw").mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockRejectedValue(new Error("timeout"));
  vi.spyOn(api, "restoreAdapter").mockResolvedValue(true);
  const root = document.createElement("div");
  document.body.append(root);
  let dispose = mount(root);
  try {
    const input = root.querySelector<HTMLInputElement>("input[type=text]")!;
    const submit = (text: string) => {
      input.value = text;
      input.dispatchEvent(new Event("input"));
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    };
    submit("ATI");
    [...root.querySelectorAll("button")].find(b => b.textContent === t("terminal.clear"))!.click();
    submit("ATRV");
    root.querySelector("button")!.click();
    expect(send).toHaveBeenCalledTimes(1);
    expect(input.value).toBe("ATRV");
    dispose?.();
    root.replaceChildren();
    dispose = mount(root);
    const shortcut = root.querySelector("button")!;
    expect(shortcut.disabled).toBe(true);
    state.linkRevision++;
    emit("connection");
    shortcut.click();
    first.resolve("old answer");
    await first.promise;
    expect(shortcut.disabled).toBe(true);
    second.resolve("new answer");
    await second.promise;
    expect(root.textContent).not.toContain("old answer");
    expect(root.textContent).toContain("new answer");
    shortcut.click();
    await vi.waitFor(() => expect(shortcut.disabled).toBe(false));
    expect(root.textContent).toContain("timeout");
  } finally {
    dispose?.();
    state.connection = "disconnected";
    emit("connection");
    root.remove();
    vi.restoreAllMocks();
  }
});
