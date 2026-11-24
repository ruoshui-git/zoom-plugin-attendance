// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import AttendanceFilterPanel from "./AttendanceFilterPanel.svelte";

describe("Tooltip", () => {
  afterEach(() => { cleanup(); vi.useRealTimers(); document.documentElement.style.zoom = ""; });

  it.each([{ zoom: "1.5", expected: "200" }, { zoom: "1", expected: "300" }])("positions trigger in CSS pixels at zoom $zoom", async ({ zoom, expected }) => {
    document.documentElement.style.zoom = zoom;
    vi.useFakeTimers();
    render(AttendanceFilterPanel, { rows: [], language: "en", initiallyOpen: true });
    const reset = screen.getByRole("button", { name: "Reset All" });
    const bubble = document.getElementById(reset.getAttribute("aria-describedby")!)!;
    const host = bubble.parentElement!;
    const trigger = host.firstElementChild as HTMLElement;
    trigger.getBoundingClientRect = () => ({ left: 300, right: 320, top: 300, bottom: 320, width: 20, height: 20, x: 300, y: 300, toJSON: () => ({}) } as DOMRect);
    await fireEvent.mouseEnter(host);
    await vi.advanceTimersByTimeAsync(400);
    expect(Number.parseFloat(bubble.style.left)).toBeCloseTo(310 / Number(zoom), 0);
    expect(Number.parseFloat(bubble.style.top)).toBeLessThan(300);
    if (zoom === "1.5") expect(Number.parseFloat(bubble.style.top)).toBeCloseTo(200 - 6 - bubble.offsetHeight, 0);
  });

  it("shows on hover and focus after the delay, hides on leave, blur and Escape, and is linked by aria-describedby", async () => {
    vi.useFakeTimers();
    render(AttendanceFilterPanel, { rows: [], language: "en", initiallyOpen: true });
    const reset = screen.getByRole("button", { name: "Reset All" });
    const tip = document.getElementById(reset.getAttribute("aria-describedby")!)!;
    expect(tip.getAttribute("role")).toBe("tooltip");
    expect(tip.textContent).toBe("Reset All");
    expect(tip.classList.contains("visible")).toBe(false);
    await fireEvent.mouseEnter(reset.parentElement!);
    await vi.advanceTimersByTimeAsync(400);
    expect(tip.classList.contains("visible")).toBe(true);
    await fireEvent.mouseLeave(reset.parentElement!);
    expect(tip.classList.contains("visible")).toBe(false);
    await fireEvent.focusIn(reset);
    await vi.advanceTimersByTimeAsync(400);
    expect(tip.classList.contains("visible")).toBe(true);
    await fireEvent.keyDown(reset, { key: "Escape" });
    expect(tip.classList.contains("visible")).toBe(false);
    await fireEvent.focusIn(reset);
    await vi.advanceTimersByTimeAsync(400);
    await fireEvent.focusOut(reset);
    expect(tip.classList.contains("visible")).toBe(false);
  });
});
