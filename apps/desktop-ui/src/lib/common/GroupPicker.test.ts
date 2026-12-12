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
});
