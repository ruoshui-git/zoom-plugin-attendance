// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { createSortable } from "@dnd-kit/svelte/sortable";
import AttendanceFilterPanel from "./AttendanceFilterPanel.svelte";

vi.mock("@dnd-kit/svelte/sortable", { spy: true });

describe("AttendanceFilterPanel", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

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

  it("includes historical codes and distinguishes a legacy code from actual Ungrouped", async () => {
    const onRows = vi.fn();
    const rows = [
      { canonicalName: "Historical", group: "OLD" },
      { canonicalName: "Unassigned", group: "__UNGROUPED__" },
      { canonicalName: "Legacy", group: "未分组" },
    ];
    const { container } = render(AttendanceFilterPanel, {
      rows, configGroups: [{ code: "未分组", name: "Legacy name" }], mode: "roster", onRows,
    });
    const section = container.querySelector('[data-section="group"]')!;
    expect(section.querySelector('[data-filter-focus="group:OLD"]')).toBeTruthy();
    expect(section.querySelector('[data-filter-focus="group:未分组"]')).toBeTruthy();
    const ungrouped = section.querySelector('[data-filter-focus="group:"]')!;
    expect(ungrouped.textContent).toContain("Ungrouped");
    await fireEvent.click(ungrouped);
    expect(onRows.mock.lastCall?.[0]).toEqual(expect.arrayContaining([rows[0], rows[2]]));
    expect(onRows.mock.lastCall?.[0]).not.toContain(rows[1]);

    await fireEvent.input(screen.getByRole("searchbox", { name: "Search groups" }), { target: { value: "lEgAcY nAmE" } });
    expect((section.querySelector('[data-filter-focus="group:OLD"]')?.closest(".chip-wrapper") as HTMLElement).hidden).toBe(true);
    expect((section.querySelector('[data-filter-focus="group:未分组"]')?.closest(".chip-wrapper") as HTMLElement).hidden).toBe(false);
    await fireEvent.input(screen.getByRole("textbox", { name: "Search names or groups" }), { target: { value: "lEgAcY nAmE" } });
    expect(onRows.mock.lastCall?.[0]).toEqual([rows[2]]);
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

  it("bypasses a disabled section, locks its chips, and restores it on Reset All", async () => {
    const onRows = vi.fn();
    const rows = [
      { canonicalName: "Zoe", group: "A" },
      { canonicalName: "Ada", group: "B" },
    ];
    const { container } = render(AttendanceFilterPanel, { rows, roster: rows, mode: "roster", onRows });
    const section = container.querySelector('[data-section="group"]')!;
    const groupSwitch = screen.getByRole<HTMLInputElement>("switch", { name: "Groups" });
    const chips = Array.from(section.querySelectorAll<HTMLButtonElement>(".filter-chip"));
    const sortables = vi.mocked(createSortable).mock.results.map(({ value }) => value.sortable);
    const groupChip = sortables.find(({ id }) => id === "group:B")!;
    const groupSection = sortables.find(({ id }) => id === "section:group")!;

    await fireEvent.click(chips[1]);
    expect(onRows.mock.lastCall?.[0]).toEqual([rows[0]]);
    await fireEvent.click(groupSwitch);
    expect(groupSwitch.checked).toBe(false);
    expect(onRows.mock.lastCall?.[0]).toEqual([rows[1], rows[0]]);
    expect(chips.every((chip) => chip.disabled)).toBe(true);
    expect(groupChip.draggable.disabled).toBe(true);
    expect(groupSection.draggable.disabled).toBe(false);
    expect(container.querySelector(".filter-toggle-btn")?.textContent).toContain("Groups Off");

    await fireEvent.click(screen.getByRole("button", { name: "Reset All" }));
    expect(groupSwitch.checked).toBe(true);
    expect(chips.every((chip) => !chip.disabled)).toBe(true);
    expect(groupChip.draggable.disabled).toBe(false);
    expect(onRows.mock.lastCall?.[0]).toEqual(rows);
    expect(container.querySelector(".filter-toggle-btn")?.textContent).toContain("Groups 2/2");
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

  it("commits chip order after idle, remounts only that list, and restores chip focus", async () => {
    const onRows = vi.fn();
    const { container } = render(AttendanceFilterPanel, {
      rows: [{ canonicalName: "On", group: "on", cameraOnMinutes: 1 }, { canonicalName: "Off", group: "on", cameraOnMinutes: 0 }],
      roster: [{ group: "on" }],
      mode: "roster",
      onRows,
    });
    const sortables = vi.mocked(createSortable).mock.results.map(({ value }) => value.sortable);
    const source = sortables.find(({ id }) => id === "camera:on")!;
    const target = sortables.find(({ id }) => id === "camera:off")!;
    const manager = source.manager!;
    const groupList = container.querySelector('[data-filter-list="group"]');
    const cameraList = container.querySelector('[data-filter-list="camera"]')!;
    const handle = source.draggable.handle as HTMLButtonElement;
    expect(source.element?.parentElement).toBe(cameraList);
    expect(source.element?.contains(handle)).toBe(true);
    expect(manager.registry.draggables.get("group:on")?.data.value).toBe("on");
    expect(manager.registry.draggables.get("camera:on")).toBe(source.draggable);
    handle.focus();

    const { status } = manager.dragOperation;
    status.set("dragging" as typeof status.current);
    const operation = { ...manager.dragOperation.snapshot(), source: source.draggable, target: target.droppable };
    manager.monitor.dispatch("dragstart", { operation, cancelable: false });
    target.element!.after(source.element!); // Simulate the optimistic DOM move.
    manager.monitor.dispatch("dragend", { operation, canceled: false, suspend: () => ({ resume() {}, abort() {} }) });
    await tick();

    expect(container.querySelector('[data-filter-list="camera"]')).toBe(cameraList);
    expect(onRows.mock.lastCall?.[0].map((row: any) => row.canonicalName)).toEqual(["On", "Off"]);

    manager.dragOperation.reset();
    await tick();
    await tick();
    expect(container.querySelector('[data-filter-list="camera"]')).not.toBe(cameraList);
    expect(container.querySelector('[data-filter-list="group"]')).toBe(groupList);
    expect(onRows.mock.lastCall?.[0].map((row: any) => row.canonicalName)).toEqual(["Off", "On"]);
    expect(document.activeElement).toBe(container.querySelector('[data-filter-focus="camera:on"]'));
  });

  it("keeps the manually ordered survivors and appends newcomers in profile order when live groups change", async () => {
    const rows = (codes: string[]) => codes.map((group) => ({ canonicalName: group, group }));
    const profile = { groupSortOrder: ["A*", "B*", "C*", "X*"] };
    const { container, rerender } = render(AttendanceFilterPanel, { rows: rows(["A1", "B1", "C1", "X1"]), profile, mode: "roster" });
    const order = () => Array.from(container.querySelectorAll<HTMLElement>('[data-filter-list="group"] [data-filter-focus]')).map((chip) => chip.dataset.filterFocus);
    const sortables = vi.mocked(createSortable).mock.results.map(({ value }) => value.sortable);
    const source = sortables.find(({ id }) => id === "group:C1")!;
    const target = sortables.find(({ id }) => id === "group:A1")!;
    const manager = source.manager!;
    const { status } = manager.dragOperation;
    status.set("dragging" as typeof status.current);
    const operation = { ...manager.dragOperation.snapshot(), source: source.draggable, target: target.droppable };
    manager.monitor.dispatch("dragstart", { operation, cancelable: false });
    target.element!.before(source.element!);
    manager.monitor.dispatch("dragend", { operation, canceled: false, suspend: () => ({ resume() {}, abort() {} }) });
    manager.dragOperation.reset();
    await tick();
    await tick();
    expect(order()).toEqual(["group:C1", "group:A1", "group:B1", "group:X1"]);

    await rerender({ rows: rows(["X1", "B1", "C1", "B2", "A2"]), profile: { ...profile } });
    expect(order()).toEqual(["group:C1", "group:B1", "group:X1", "group:A2", "group:B2"]);
    await fireEvent.click(screen.getByRole("button", { name: "Reset All" }));
    expect(order()).toEqual(["group:A2", "group:B1", "group:B2", "group:C1", "group:X1"]);
  });
});
