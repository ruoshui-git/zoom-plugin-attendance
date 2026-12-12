// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import GroupsWorkspace from "./GroupsWorkspace.svelte";
import * as api from "./api";
import type { MeetingProfile } from "./models";

vi.mock("./api", async (importOriginal) => ({
  ...await importOriginal<typeof api>(),
  saveRosterGroups: vi.fn(),
  renameRosterGroup: vi.fn(),
  deleteRosterGroup: vi.fn(),
  loadConfig: vi.fn(),
  previewRosterGroupsCsv: vi.fn(),
  commitRosterGroupsCsv: vi.fn(),
}));

const revisions = { groups: 1, roster: 2, profiles: 3 };
const groups = [{ code: "A2", name: "Arts" }, { code: "A10", name: "Administration" }, { code: "Old*1", name: "" }];
const profile = (id: string, name: string, includedSubgroups: string[], groupSortOrder: string[] = []) =>
  ({ id, name, includedSubgroups, groupSortOrder }) as MeetingProfile;

afterEach(() => { cleanup(); vi.resetAllMocks(); });

describe("Groups workspace", () => {
  it("sorts codes numerically, displays separate inactive and exact profile counts, and searches by name", async () => {
    const { container } = render(GroupsWorkspace, {
      groups: [groups[1], groups[0], groups[2]],
      revisions,
      roster: [{ group: " A2 " }, { group: "A2", active: false }, { group: "a2" }],
      profiles: [profile("exact", "Art class", [" A2 "], ["A2"]), profile("wildcard", "All A", ["A*"])],
    });
    const rows = container.querySelectorAll("tbody tr");
    expect(rows[0].querySelector("td")?.textContent).toContain("A2");
    expect(rows[0].textContent).toContain("2 (1 inactive)");
    expect(rows[0].querySelectorAll("td")[3].textContent).toBe("1");
    expect(screen.getByText("Invalid code — rename it")).toBeTruthy();
    await fireEvent.input(screen.getByRole("searchbox", { name: "Search groups" }), { target: { value: "aRtS" } });
    expect(container.querySelectorAll("tbody tr")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Edit A2" })).toBeTruthy();
  });

  it("rejects a case collision and lets an existing legacy code keep its identity during a name edit", async () => {
    render(GroupsWorkspace, { groups, revisions });
    await fireEvent.click(screen.getByRole("button", { name: "Add group" }));
    await fireEvent.input(screen.getByLabelText("Group code"), { target: { value: "a2" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(screen.getByRole("alert").textContent).toContain("already in use");
    expect(api.saveRosterGroups).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await fireEvent.click(screen.getByRole("button", { name: "Edit Old*1" }));
    await fireEvent.input(screen.getByLabelText("Group name"), { target: { value: " Legacy group " } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(api.saveRosterGroups).toHaveBeenCalledExactlyOnceWith([...groups.slice(0, 2), { code: "Old*1", name: "Legacy group" }], 1);
  });

  it("reviews exact fields and only lost wildcard matches before renaming", async () => {
    render(GroupsWorkspace, { groups, revisions, profiles: [profile("p", "Arts scope", ["A2", "A**", "*2"], ["A2"])] });
    await fireEvent.click(screen.getByRole("button", { name: "Edit A2" }));
    await fireEvent.input(screen.getByLabelText("Group code"), { target: { value: "B2" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    const review = screen.getByRole("dialog", { name: "Change group code" });
    expect(review.textContent).toContain("Past records show the change too");
    expect(review.textContent).toContain("Exact code in included groups");
    expect(review.textContent).toContain("Exact code in group sort order");
    expect(within(review).getByText("A**")).toBeTruthy();
    expect(within(review).queryByText("*2")).toBeNull();
    expect(api.renameRosterGroup).not.toHaveBeenCalled();
    await fireEvent.click(within(review).getByRole("button", { name: "Confirm change" }));
    expect(api.renameRosterGroup).toHaveBeenCalledExactlyOnceWith({ from: "A2", to: "B2", name: undefined, expectedRevisions: revisions });
  });

  it("names a blocked profile and reloads a stale allowed deletion for explicit reconfirmation", async () => {
    const { rerender } = render(GroupsWorkspace, {
      groups, revisions, profiles: [profile("blocked", "Art class", ["A2"]), profile("allowed", "Office", ["*"], ["A10"])],
    });
    await fireEvent.click(screen.getByRole("button", { name: "Delete A2" }));
    expect(screen.getByRole("alert").textContent).toContain("Art class");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Confirm delete" }).disabled).toBe(true);
    expect(api.deleteRosterGroup).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await fireEvent.click(screen.getByRole("button", { name: "Delete A10" }));
    expect(screen.getByText("Exact code in group sort order")).toBeTruthy();

    const updated = { ...revisions, roster: 12 };
    vi.mocked(api.deleteRosterGroup).mockRejectedValueOnce(new api.GroupApiError(409, { error: "stale_revision", key: "roster", revision: 12 }));
    vi.mocked(api.loadConfig).mockImplementationOnce(() => rerender({ revisions: updated, roster: [{ group: "A10" }] }));
    await fireEvent.click(screen.getByRole("button", { name: "Confirm delete" }));
    expect(await screen.findByRole("status")).toBeTruthy();
    expect(screen.getByText("Members affected · 1 (0 inactive)")).toBeTruthy();
    expect(api.deleteRosterGroup).toHaveBeenCalledExactlyOnceWith({ code: "A10", expectedRevisions: revisions });
    const confirm = screen.getByRole<HTMLButtonElement>("button", { name: "Confirm delete" });
    await waitFor(() => expect(confirm.disabled).toBe(false));
    await fireEvent.click(confirm);
    expect(api.deleteRosterGroup).toHaveBeenLastCalledWith({ code: "A10", expectedRevisions: updated });
  });

  it("commits the same quoted CSV source and requires review of a refreshed stale preview", async () => {
    const csv = 'code,name,delete\nAA,"Team， North",\nA2,,yes';
    const updated = { ...revisions, groups: 9 };
    const changes: api.GroupCsvChange[] = [
      { row: 2, action: "Add", code: "AA", before: null, after: { code: "AA", name: "Team， North" }, notes: "" },
      { row: 3, action: "Reject", code: "A2", before: groups[0], after: null, notes: "Change Art class first." },
    ];
    vi.mocked(api.previewRosterGroupsCsv)
      .mockResolvedValueOnce({ expectedRevisions: revisions, changes, value: [] })
      .mockResolvedValueOnce({ expectedRevisions: updated, changes, value: [] });
    vi.mocked(api.commitRosterGroupsCsv).mockRejectedValueOnce(new api.GroupApiError(409, { error: "stale_revision", key: "groups", revision: 9 }));
    render(GroupsWorkspace, { groups, revisions, exportLanguage: "zh-Hans" });
    const downloadPaths: (string | null)[] = [];
    const download = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      downloadPaths.push(this.getAttribute("href"));
    });
    try {
      await fireEvent.click(screen.getByRole("button", { name: "Export CSV" }));
      expect(downloadPaths).toEqual(["/api/config/groups/export?language=zh"]);
    } finally {
      download.mockRestore();
    }
    await fireEvent.click(screen.getByRole("button", { name: "Import CSV" }));
    await fireEvent.input(screen.getByLabelText("CSV content"), { target: { value: csv } });
    await fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    const commit = await screen.findByRole("button", { name: "Commit 1 change" });
    expect(screen.getByText("Change Art class first.")).toBeTruthy();
    await fireEvent.click(commit);
    await waitFor(() => expect(api.previewRosterGroupsCsv).toHaveBeenCalledTimes(2));
    expect(api.previewRosterGroupsCsv).toHaveBeenLastCalledWith({ csv });
    expect(api.commitRosterGroupsCsv).toHaveBeenCalledExactlyOnceWith({ csv, expectedRevisions: revisions });
    const refreshed = await screen.findByRole<HTMLButtonElement>("button", { name: "Commit 1 change" });
    await waitFor(() => expect(refreshed.disabled).toBe(false));
    await fireEvent.click(refreshed);
    expect(api.commitRosterGroupsCsv).toHaveBeenLastCalledWith({ csv, expectedRevisions: updated });
  });

  it("renders the accepted delete impact from the server even when the local configuration is stale", async () => {
    vi.mocked(api.previewRosterGroupsCsv).mockResolvedValue({
      expectedRevisions: { groups: 4, roster: 5, profiles: 6 },
      value: [],
      changes: [{ row: 2, action: "Delete", code: "A2", before: groups[0], after: null, notes: "", impact: {
        total: 12, inactive: 3, affected: [
          { id: "current", name: "Server profile", scope: true, sort: true, losses: [{ field: "groupSortOrder", token: "A*" }] },
          { id: "unnamed", name: "", scope: false, sort: true, losses: [] },
        ],
      } }],
    });
    render(GroupsWorkspace, { groups, revisions, roster: [{ group: "A2" }], profiles: [profile("stale", "Old profile", ["A2"])] });
    expect(screen.getByText("3 records").closest(".panel-title")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Export CSV" }).closest(".panel-title")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Import CSV" }));
    await fireEvent.input(screen.getByLabelText("CSV content"), { target: { value: "code,delete\nA2,yes" } });
    await fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    const dialog = await screen.findByRole("dialog", { name: "Groups import preview" });
    expect(dialog.textContent).toContain("Members affected · 12 (3 inactive)");
    expect(dialog.textContent).toContain("Profiles affected · 2");
    expect(dialog.textContent).toMatch(/Server profile\s*· Included groups\s*· Group sort order/);
    const loss = within(dialog).getByText("A*").closest("div");
    expect(loss?.textContent).toMatch(/^Group sort order\s*·/);
    expect(loss?.textContent).toContain("will no longer match");
    expect(dialog.textContent).toMatch(/unnamed\s*· Group sort order/);
    expect(dialog.textContent).not.toContain("Old profile");
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Commit 1 change" }).disabled).toBe(false);
  });
});
