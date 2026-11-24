// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import Toast from "./Toast.svelte";
import { get } from "svelte/store";
import { toast } from "../toast";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

describe("Toast", () => {
  afterEach(cleanup);
  it("renders type, message and close button and dismisses on click", async () => {
    let result: ReturnType<typeof render>;
    const onDismiss = vi.fn(async (id: string) => { await result.rerender({ toasts: [], onDismiss }); });
    result = render(Toast, { props: { toasts: [{ id: "a", type: "error", message: "Could not save", duration: 5000, remainingTime: 5000, paused: false }], onDismiss } });
    expect(screen.getByText("Could not save")).toBeTruthy();
    expect(screen.getByText("Could not save").closest(".toast")?.classList.contains("toast-error")).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onDismiss).toHaveBeenCalledWith("a");
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(screen.queryByText("Could not save")).toBeNull();
  });

  it("is not offset by a stale global .toast rule and its container is not a clipping scroll box", () => {
    // An old global `.toast{position:fixed;top:20px;right:24px}` shifted every toast inside a clipped container.
    const globalCss = readFileSync(resolve(process.cwd(), "src/style.css"), "utf8");
    expect(globalCss).not.toMatch(/(^|[}\s,])\.toast\s*[{,]/);
    const own = readFileSync(resolve(process.cwd(), "src/lib/common/Toast.svelte"), "utf8");
    const container = own.match(/\.toast-container\{[^}]*\}/)![0];
    expect(container).not.toMatch(/overflow|max-height|100v[hw]/);
  });

  it("counts the progress bar down while the store re-emits every 50ms, per toast when stacked", async () => {
    vi.useFakeTimers();
    try {
      const first = toast.show("first", "info", 1000);
      await vi.advanceTimersByTimeAsync(500);
      const second = toast.show("second", "info", 1000);
      const { container, rerender } = render(Toast, { toasts: get(toast), onDismiss: () => {} });
      // Like App.svelte's `toasts={$toast}`: every store emit hands the component a new list.
      const unsubscribe = toast.subscribe((items) => { rerender({ toasts: items, onDismiss: () => {} }); });
      await vi.advanceTimersByTimeAsync(200);
      unsubscribe();
      const widths = Array.from(container.querySelectorAll<HTMLElement>(".toast-progress-bar")).map((bar) => parseFloat(bar.style.width));
      expect(widths[0]).toBeGreaterThan(25); expect(widths[0]).toBeLessThan(35);
      expect(widths[1]).toBeGreaterThan(75); expect(widths[1]).toBeLessThan(85);
      toast.dismiss(first); toast.dismiss(second);
    } finally { vi.useRealTimers(); }
  });
});
