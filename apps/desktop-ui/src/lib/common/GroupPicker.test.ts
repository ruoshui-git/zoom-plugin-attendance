// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import GroupPicker from "./GroupPicker.svelte";
import { rootZoom } from "../css-zoom";

afterEach(() => {
  cleanup();
  document.documentElement.style.zoom = "";
});

describe("GroupPicker", () => {
  it("finds a named legacy code, distinguishes it from Ungrouped, and offers Keep current", async () => {
    const onCreate = vi.fn();
    render(GroupPicker, { groups: [{ code: "未分组", name: "Legacy code" }, { code: "ART", name: "Fine Arts" }], keepCurrent: true, value: null, label: "Group", onCreate });
    await fireEvent.click(screen.getByRole("button", { name: "Group, Keep current" }));
    expect(screen.getByRole("button", { name: "Keep current" })).toBeTruthy();
    const search = screen.getByRole("textbox", { name: "Group" });
    await fireEvent.input(search, { target: { value: "LeGaCy" } });
    await fireEvent.click(screen.getByRole("button", { name: "未分组 — Legacy code" }));
    expect(screen.getByRole("button", { name: "Group, 未分组" })).toBeTruthy();
    expect(onCreate).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByRole("button", { name: "Group, 未分组" }));
    await fireEvent.click(screen.getByRole("button", { name: "Ungrouped" }));
    expect(screen.getByRole("button", { name: "Group, Ungrouped" })).toBeTruthy();
  });

  it("validates a typed code before creating it and anchors the popup at zoom 1.45", async () => {
    document.documentElement.style.zoom = "1.45";
    expect(rootZoom()).toBe(1.45);
    const onCreate = vi.fn().mockResolvedValue(undefined);
    const { container } = render(GroupPicker, { label: "Group", onCreate });
    const trigger = screen.getByRole("button", { name: "Group, Ungrouped" });
    vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue(new DOMRect(145, 145, 290, 29));
    await fireEvent.click(trigger);
    const popup = container.querySelector<HTMLElement>(".popup")!;
    expect(popup.style.left).toBe("100px");
    expect(popup.style.top).toBe("124px");
    const input = screen.getByRole("textbox", { name: "Group" });

    await fireEvent.input(input, { target: { value: "A，B" } });
    expect(screen.getByRole("alert").textContent).toContain("list separators");
    await fireEvent.keyDown(input, { key: "Enter" });
    expect(onCreate).not.toHaveBeenCalled();

    await fireEvent.input(input, { target: { value: " TEAM " } });
    await fireEvent.click(screen.getByRole("button", { name: "Create group “TEAM”" }));
    expect(onCreate).toHaveBeenCalledExactlyOnceWith("TEAM");
    await waitFor(() => expect(screen.getByRole("button", { name: "Group, TEAM" })).toBeTruthy());
  });

  it.each([1, 1.45])("uses available space below and flips only when that space is short at zoom %s", async (zoom) => {
    document.documentElement.style.zoom = String(zoom);
    const { container } = render(GroupPicker, { label: "Group" });
    const trigger = screen.getByRole("button", { name: "Group, Ungrouped" });
    const rect = vi.spyOn(trigger, "getBoundingClientRect");
    rect.mockReturnValue(new DOMRect(20 * zoom, window.innerHeight - 180 * zoom, 130 * zoom, 30 * zoom));
    await fireEvent.click(trigger);
    let popup = container.querySelector<HTMLElement>(".popup")!;
    expect(popup.style.top).not.toBe("");
    expect(popup.style.bottom).toBe("");
    expect(parseFloat(popup.style.maxHeight)).toBeCloseTo(142);
    await fireEvent.keyDown(screen.getByRole("textbox", { name: "Group" }), { key: "Escape" });

    rect.mockReturnValue(new DOMRect(20 * zoom, window.innerHeight - 70 * zoom, 130 * zoom, 30 * zoom));
    await fireEvent.click(trigger);
    popup = container.querySelector<HTMLElement>(".popup")!;
    expect(popup.style.top).toBe("");
    expect(parseFloat(popup.style.bottom)).toBeCloseTo(74);
  });

  it("selects the submitted code when the search changes during creation", async () => {
    let release!: () => void;
    const onCreate = vi.fn(() => new Promise<void>((resolve) => { release = resolve; }));
    render(GroupPicker, { label: "Group", onCreate });
    await fireEvent.click(screen.getByRole("button", { name: "Group, Ungrouped" }));
    const search = screen.getByRole("textbox", { name: "Group" });
    await fireEvent.input(search, { target: { value: "FIRST" } });
    await fireEvent.click(screen.getByRole("button", { name: "Create group “FIRST”" }));
    await fireEvent.input(search, { target: { value: "SECOND" } });
    release();
    expect(await screen.findByRole("button", { name: "Group, FIRST" })).toBeTruthy();
    expect(onCreate).toHaveBeenCalledExactlyOnceWith("FIRST");
  });

  it.each(["escape", "selection"])("ignores old creation completion after %s and reopening", async (reason) => {
    let release!: () => void;
    const onCreate = () => new Promise<void>((resolve) => { release = resolve; });
    render(GroupPicker, { label: "Group", groups: [{ code: "OTHER", name: "" }], onCreate });
    await fireEvent.click(screen.getByRole("button", { name: "Group, Ungrouped" }));
    const search = screen.getByRole("textbox", { name: "Group" });
    await fireEvent.input(search, { target: { value: "FIRST" } });
    await fireEvent.click(screen.getByRole("button", { name: "Create group “FIRST”" }));
    if (reason === "escape") await fireEvent.keyDown(search, { key: "Escape" });
    else {
      await fireEvent.input(search, { target: { value: "OTHER" } });
      await fireEvent.click(screen.getByRole("button", { name: "OTHER" }));
    }
    const trigger = screen.getByRole("button", { name: reason === "escape" ? "Group, Ungrouped" : "Group, OTHER" });
    await fireEvent.click(trigger);
    release();
    await fireEvent.input(screen.getByRole("textbox", { name: "Group" }), { target: { value: "THIRD" } });
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Create group “THIRD”" }).disabled).toBe(false);
  });

  it("moves up and down between options and search, scrolls the option into view, and returns focus on Escape", async () => {
    render(GroupPicker, { label: "Group", groups: [{ code: "ONE", name: "" }, { code: "TWO", name: "" }] });
    const trigger = screen.getByRole("button", { name: "Group, Ungrouped" });
    await fireEvent.click(trigger);
    const search = screen.getByRole("textbox", { name: "Group" });
    const one = screen.getByRole("button", { name: "ONE" });
    const two = screen.getByRole("button", { name: "TWO" });
    const scroll = vi.spyOn(two, "scrollIntoView");
    const parent = vi.fn();
    window.addEventListener("keydown", parent);
    try {
      await fireEvent.keyDown(search, { key: "ArrowUp" });
      expect(document.activeElement).toBe(two);
      expect(scroll).toHaveBeenCalledWith({ block: "nearest" });
      await fireEvent.keyDown(two, { key: "ArrowUp" });
      expect(document.activeElement).toBe(one);
      await fireEvent.keyDown(one, { key: "ArrowDown" });
      expect(document.activeElement).toBe(two);
      await fireEvent.keyDown(two, { key: "ArrowDown" });
      expect(document.activeElement).toBe(search);
      await fireEvent.keyDown(search, { key: "ArrowDown" });
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Ungrouped" }));
      parent.mockClear();
      await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(document.activeElement).toBe(trigger);
      expect(parent).not.toHaveBeenCalled();
    } finally { window.removeEventListener("keydown", parent); }
  });
});
