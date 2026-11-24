// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import AttendanceFilterPanel from "./AttendanceFilterPanel.svelte";

describe("AttendanceFilterPanel", () => {
  afterEach(cleanup);

  it("renders roster sections, toggles group chips, and emits sorted filtered rows", async () => {
    const onRows = vi.fn();
    const rows = [
      { canonicalName: "Zoe", group: "B", isExpected: true, currentStatus: "present", pinyin: "zoe" },
      { canonicalName: "Ada", group: "A", isExpected: true, currentStatus: "present", pinyin: "ada" },
      { canonicalName: "Visitor", group: "A", isExpected: false, currentStatus: "present", pinyin: "visitor" },
    ];
    const { container } = render(AttendanceFilterPanel, {
      rows,
      roster: [{ group: "A" }, { group: "B" }],
      mode: "roster",
      initiallyOpen: true,
      onRows,
    });
    expect(container.querySelector('[data-section="expectation"]')).toBeTruthy();
    expect(container.querySelector('[data-section="group"]')).toBeTruthy();
    expect(onRows.mock.lastCall?.[0].map((row: any) => row.canonicalName)).toEqual(["Ada", "Zoe", "Visitor"]);
    await fireEvent.click(Array.from(container.querySelectorAll(".filter-chip")).find((chip) => chip.textContent?.includes("B"))!);
    expect(onRows.mock.lastCall?.[0].map((row: any) => row.canonicalName)).toEqual(["Ada", "Visitor"]);
  });

  it("shows only Camera in generic mode", () => {
    const { container } = render(AttendanceFilterPanel, { rows: [], mode: "generic", initiallyOpen: true });
    expect(container.querySelector('[data-section="camera"]')).toBeTruthy();
    expect(container.querySelector('[data-section="group"]')).toBeNull();
    expect(container.querySelector('[data-section="expectation"]')).toBeNull();
    expect(container.textContent).toContain("Filters & Sort · Camera 3/3");
    expect(container.textContent).not.toContain("groups 0/0");
  });

  it("filters camera-off rows with the now basis", async () => {
    const onRows = vi.fn();
    const rows = [
      { canonicalName: "On", isCurrentlyPresent: true, media: { videoOn: true } },
      { canonicalName: "Off", isCurrentlyPresent: true, media: { videoOn: false } },
    ];
    const { container } = render(AttendanceFilterPanel, { rows, cameraBasis: "now", initiallyOpen: true, onRows });
    const chip = Array.from(container.querySelectorAll(".filter-chip")).find((item) => item.textContent?.includes("Camera off"))!;
    await fireEvent.click(chip);
    expect(onRows.mock.lastCall?.[0].map((row: any) => row.canonicalName)).toEqual(["On"]);
    await fireEvent.click(screen.getByRole("button", { name: "Reset All" }));
    expect(onRows.mock.lastCall?.[0].map((row: any) => row.canonicalName)).toEqual(["On", "Off"]);
  });

  it("shows historical camera labels", () => {
    const { container } = render(AttendanceFilterPanel, { rows: [{ cameraOnMinutes: 1 }], initiallyOpen: true });
    expect(container.textContent).toContain("Turned on");
  });

  it("puts Camera in the sortable section list in roster mode and collapses it with Collapse All", async () => {
    const rows = [{ canonicalName: "Ada", group: "A", isExpected: true, cameraOnMinutes: null }];
    const { container } = render(AttendanceFilterPanel, { rows, roster: [{ group: "A" }], mode: "roster", initiallyOpen: true });
    const sections = Array.from(container.querySelectorAll(".section-wrapper > .filter-group")).map((el) => el.getAttribute("data-section"));
    expect(sections).toEqual(["group", "camera"]);
    expect(container.textContent).toContain("Filters & Sort · Groups 1/1 · Camera 3/3");
    expect(container.querySelectorAll('.filter-chip .chip-grip').length).toBe(container.querySelectorAll('.filter-chip').length);
    expect(container.querySelector('[data-section="camera"] .drag-handle')).toBeTruthy();
    const noData = Array.from(container.querySelectorAll('[data-section="camera"] .filter-chip')).find((chip) => chip.textContent?.includes("No data"))!;
    expect(noData.getAttribute("title")).toBeNull();
    expect(noData.textContent).toContain("· 1");
    await fireEvent.click(screen.getByRole("button", { name: "Collapse All" }));
    expect(container.querySelector('[data-section="camera"] .filter-chip')).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "Expand All" }));
    expect(container.querySelector('[data-section="camera"] .filter-chip')).toBeTruthy();
  });
});
