// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, cleanup, waitFor } from "@testing-library/svelte";
import ConfigWorkspace from "./ConfigWorkspace.svelte";

describe("configuration import preview component", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("sends pasted CSV to Rust and renders the returned row preview", async () => {
    const preview = {
      revision: 4,
      changes: [
        {
          row: 2,
          action: "Add",
          id: 3,
          before: null,
          after: { canonicalName: "Ada" },
          notes: "",
          aliasImpact: 0,
        },
      ],
      value: [
        {
          personId: 3,
          canonicalName: "Ada",
          pinyin: "ada",
          group: "",
          active: true,
        },
      ],
    };
    const fetchMock = vi
      .fn()
      .mockResolvedValue({ ok: true, json: async () => preview });
    vi.stubGlobal("fetch", fetchMock);
    render(ConfigWorkspace, { language: "en", roster: [], aliases: [] });
    await fireEvent.click(screen.getByText("Import"));
    await fireEvent.input(
      screen.getByPlaceholderText("Or paste CSV content here…"),
      {
        target: { value: "canonicalName\nAda" },
      },
    );
    await fireEvent.click(screen.getByText("Preview"));
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/config/roster/import/preview",
      expect.objectContaining({ method: "POST" }),
    );
    expect(await screen.findByText("Add")).toBeTruthy();
    expect(document.body.textContent).toContain("Name: Ada");
    expect(document.body.textContent).toContain("Total Rows");
    expect(document.body.textContent).toContain("Applicable");
  });

  it("summarizes mixed changes and shows only changed update fields", async () => {
    const preview = { revision: 1, value: [], changes: [
      { row: 2, action: "add", id: 3, before: null, after: { canonicalName: "New" }, notes: "" },
      { row: 3, action: "update", id: 1, before: { canonicalName: "Ada", group: "A" }, after: { canonicalName: "Ada", group: "B" }, notes: "" },
      { row: 4, action: "reject", id: 0, reason: "Invalid row" },
    ] };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: true, json: async () => preview }));
    render(ConfigWorkspace, { language: "en", roster: [], aliases: [] });
    await fireEvent.click(screen.getByText("Import"));
    await fireEvent.input(screen.getByPlaceholderText("Or paste CSV content here…"), { target: { value: "csv" } });
    await fireEvent.click(screen.getByText("Preview"));
    expect((await screen.findAllByText("3")).length).toBeGreaterThan(0);
    expect(screen.getByText("Commit 2 changes")).toBeTruthy();
    expect(document.body.textContent).toContain("Group: B");
    expect(document.body.textContent).not.toContain('"canonicalName":"Ada"');
  });

  it("disables commit when there are no applicable rows", async () => {
    const preview = { revision: 1, value: [], changes: [{ row: 2, action: "reject", id: 0, reason: "bad" }] };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: true, json: async () => preview }));
    render(ConfigWorkspace, { language: "en", roster: [], aliases: [] });
    await fireEvent.click(screen.getByText("Import"));
    await fireEvent.input(screen.getByPlaceholderText("Or paste CSV content here…"), { target: { value: "csv" } });
    await fireEvent.click(screen.getByText("Preview"));
    expect((await screen.findByText("Commit 0 changes") as HTMLButtonElement).disabled).toBe(true);
  });

  it("only shows selection controls after enabling bulk select", async () => {
    render(ConfigWorkspace, {
      language: "en",
      roster: [
        {
          personId: 1,
          canonicalName: "Ada",
          pinyin: "ada",
          group: "A",
          active: true,
        },
      ],
      aliases: [],
    });
    expect(screen.queryByText("Select all filtered")).toBeNull();
    await fireEvent.click(screen.getByText("Bulk Select"));
    expect(screen.getByText("Select all filtered")).toBeTruthy();
    await fireEvent.click(screen.getByText("Select all filtered"));
    await fireEvent.click(screen.getByText("Bulk edit"));
    expect(screen.getByText("Bulk edit · 1")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Group code, Keep current" })).toBeTruthy();
    expect(screen.getByLabelText("Active status")).toBeTruthy();
  });

  it("opens the editor when a roster row is clicked", async () => {
    render(ConfigWorkspace, {
      language: "en",
      roster: [
        {
          personId: 1,
          canonicalName: "Ada",
          pinyin: "ada",
          group: "A",
          active: true,
        },
      ],
      aliases: [],
    });
    await fireEvent.click(screen.getByText("Ada"));
    expect(screen.getByText("Edit roster person")).toBeTruthy();
    expect(screen.getByLabelText("Canonical name *")).toBeTruthy();
  });

  it("previews pinyin as the name changes and saves a manual spelling", async () => {
    const fetchMock = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ value: [], revision: 1 }) });
    vi.stubGlobal("fetch", fetchMock);
    render(ConfigWorkspace, { language: "en" });
    await fireEvent.click(screen.getByRole("button", { name: /Add Person/ }));
    const name = screen.getByLabelText("Canonical name *");
    const pinyin = screen.getByLabelText("Pinyin") as HTMLInputElement;
    await fireEvent.input(name, { target: { value: "张伟" } });
    expect(pinyin.value).toBe("zhangwei");
    await fireEvent.input(pinyin, { target: { value: "Will Chang" } });
    await fireEvent.input(name, { target: { value: "张伟文" } });
    expect(pinyin.value).toBe("Will Chang");
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(fetchMock.mock.calls.filter(([, request]) => request?.method === "PUT")).toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledWith("/api/config/roster", expect.objectContaining({
      method: "PUT",
      body: expect.stringContaining('"pinyin":"Will Chang"'),
    }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledWith("/api/config/groups"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
  });

  it("assigns a nickname by typing pinyin and choosing with the keyboard", async () => {
    const fetchMock = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ value: [], revision: 1 }) });
    vi.stubGlobal("fetch", fetchMock);
    render(ConfigWorkspace, { language: "en", activeTab: "aliases", roster: [
      { personId: 7, canonicalName: "张伟", pinyin: "", active: false },
      { personId: 8, canonicalName: "李娜", pinyin: "lina", active: true },
    ] });
    await fireEvent.click(screen.getByRole("button", { name: /Add Match/ }));
    await fireEvent.input(screen.getByLabelText("Nickname *"), { target: { value: "Zoom Nickname" } });
    const picker = screen.getByRole("combobox", { name: "Search names, pinyin, or ID" });
    await fireEvent.input(picker, { target: { value: "Zhang Wei" } });
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(screen.getByRole("option", { name: /张伟/ })).toBeTruthy();
    await fireEvent.keyDown(picker, { key: "Enter" });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(fetchMock).toHaveBeenCalledWith("/api/config/aliases", expect.objectContaining({
      method: "PUT",
      body: expect.stringContaining('"personId":7'),
    }));
  });

  it("says the file has no changes instead of showing an empty table", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: true, json: async () => ({ revision: 1, value: [], changes: [] }) }));
    render(ConfigWorkspace, { language: "en", roster: [], aliases: [] });
    await fireEvent.click(screen.getByText("Import"));
    await fireEvent.input(screen.getByPlaceholderText("Or paste CSV content here…"), { target: { value: "csv" } });
    await fireEvent.click(screen.getByText("Preview"));
    expect(await screen.findByText("No changes in this file")).toBeTruthy();
  });
});
