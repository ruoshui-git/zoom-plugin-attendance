// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import { SPONSOR_LINKS } from "../lib/sponsor-links";
import { uiScale } from "../lib/stores";
import SettingsPage from "./SettingsPage.svelte";

const { success } = vi.hoisted(() => ({ success: vi.fn() }));
vi.mock("../lib/toast", () => ({ toast: { success, error: vi.fn() } }));

describe("SettingsPage UI size slider", () => {
  beforeEach(() => {
    localStorage.clear();
    uiScale.set("compact");
    success.mockClear();
  });
  afterEach(cleanup);

  it("updates its label on input and applies the scale with one toast on change", async () => {
    render(SettingsPage);
    const slider = screen.getByRole("slider", { name: "Settings panel UI size" });

    await fireEvent.input(slider, { target: { value: "2" } });
    expect(screen.getByText("Large")).toBeTruthy();
    expect(get(uiScale)).toBe("compact");
    expect(success).not.toHaveBeenCalled();

    await fireEvent.change(slider, { target: { value: "2" } });
    expect(get(uiScale)).toBe("large");
    expect(success).toHaveBeenCalledTimes(1);
    expect(success).toHaveBeenCalledWith("Settings panel UI size set to Large.");
  });
});

describe("SettingsPage donation links", () => {
  const original = { ...SPONSOR_LINKS };
  afterEach(() => {
    cleanup();
    Object.assign(SPONSOR_LINKS, original);
  });

  it("shows no donation links while both addresses are empty", () => {
    Object.assign(SPONSOR_LINKS, { kofi: "", githubSponsors: "" });
    render(SettingsPage);
    expect(screen.queryByRole("link", { name: "Support on Ko-fi" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Sponsor on GitHub" })).toBeNull();
  });

  it("shows only the link whose address is set", () => {
    Object.assign(SPONSOR_LINKS, { kofi: "https://ko-fi.com/example", githubSponsors: "" });
    render(SettingsPage);
    const link = screen.getByRole("link", { name: "Support on Ko-fi" });
    expect(link.getAttribute("href")).toBe("https://ko-fi.com/example");
    expect(link.getAttribute("target")).toBe("_blank");
    expect(screen.queryByRole("link", { name: "Sponsor on GitHub" })).toBeNull();
  });
});

describe("SettingsPage configuration preset", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("previews configuration and applies it without sending meeting records", async () => {
    const preset = {
      version: 3,
      rosterPeople: [{ personId: 1, canonicalName: "Test Person" }],
      aliasMappings: [],
      attendanceProfiles: [],
      rosterGroups: [{ code: "A", name: "Arts" }],
    };
    const revisions = { roster: 2, aliases: 3, profiles: 4, groups: 7 };
    const endpoint = "/api/import/attendflow-backup";
    const fetchMock = vi.fn((path: string, _options?: RequestInit) => Promise.resolve(Response.json(
      path === `${endpoint}/preview`
        ? { current: { roster: 5, aliases: 0, profiles: 1, groups: 3 }, incoming: { roster: 1, aliases: 0, profiles: 0, groups: 1 }, revisions }
        : path === "/api/meetings" ? [] : { revision: 4, value: [] },
    )));
    vi.stubGlobal("fetch", fetchMock);
    success.mockClear();
    render(SettingsPage);
    const input = screen.getByLabelText("Configuration preset file");
    const chooser = vi.spyOn(input, "click");
    await fireEvent.click(screen.getByRole("button", { name: "Import Configuration Preset" }));
    expect(chooser).toHaveBeenCalledOnce();

    const file = new File([JSON.stringify({ ...preset, records: [{ meeting: { instanceId: "saved-meeting" } }] })], "preset.json");
    await fireEvent.change(input, { target: { files: [file] } });
    const apply = await screen.findByRole("button", { name: "Apply Preset" });
    const rosterRow = screen.getByRole("row", { name: "Roster 5 1" });
    expect(within(rosterRow).getByRole("rowheader", { name: "Roster" })).toBeTruthy();
    expect(screen.getByRole("row", { name: "Groups 3 1" })).toBeTruthy();
    const request = (index: number) => {
      const [url, options] = fetchMock.mock.calls[index];
      return [url, JSON.parse(String(options?.body))];
    };
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(request(0)).toEqual([`${endpoint}/preview`, preset]);

    await fireEvent.click(apply);
    await waitFor(() => expect(success).toHaveBeenCalledWith("Configuration preset imported."));
    expect(request(1)).toEqual([endpoint, { ...preset, expectedRevisions: revisions }]);
    expect(screen.queryByRole("button", { name: "Apply Preset" })).toBeNull();
  });
});
