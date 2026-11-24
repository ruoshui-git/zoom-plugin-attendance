// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { meeting, record, stateValue, recordEvents, mode, language } from "../../lib/stores";
import { uiLanguage } from "../../lib/i18n-core";

const { setWindowMode } = vi.hoisted(() => ({ setWindowMode: vi.fn(() => Promise.resolve()) }));
vi.mock("../../lib/window-control", async (importOriginal) => ({ ...(await importOriginal<typeof import("../../lib/window-control")>()), setWindowMode }));
import CompactLiveView from "./CompactLiveView.svelte";

const user = (userId: number, name: string, extra: Record<string, unknown> = {}) => ({ userId, name, videoOn: true, raisedHand: false, waitingRoom: false, ...extra });

describe("CompactLiveView", () => {
  beforeEach(() => {
    vi.clearAllMocks(); uiLanguage.set("en"); language.set("en");
    meeting.set({ topic: "Weekly sync", instanceId: "i", meetingNumber: "1", startedAt: 0 } as any);
    stateValue.set({ mode: "generic" });
    mode.set("generic");
    recordEvents.set([{ kind: "users", action: "sync_all", seq: 1, at: 1, users: [
      user(1, "Ada", { raisedHand: true, videoOn: false }), user(2, "Bea", { raisedHand: true }), user(3, "Cy", { raisedHand: true }),
      user(4, "Dee", { raisedHand: true }), user(5, "Eli", { raisedHand: true, videoOn: false }), user(6, "Wai", { waitingRoom: true, videoOn: false }),
    ] }]);
    record.set({ rows: [], summary: {}, record: { movementEvents: [
      { type: "join", timestamp: "2026-11-23T10:00:00Z", screenName: "Ada" },
      { type: "leave", timestamp: "2026-11-23T10:05:00Z", screenName: "Bea" },
    ] } });
  });
  afterEach(cleanup);

  const rows = [
    { participantUUID: "a", zoomName: "Ada", tags: ["seen", "full_present"], currentStatus: "present", isCurrentlyPresent: true, media: { videoOn: true } },
    { participantUUID: "b", zoomName: "Bea", tags: ["seen", "late", "left_early", "returned"], currentStatus: "late", isCurrentlyPresent: true, media: { videoOn: false } },
  ];
  const statusSummary = { seen: 2, fullPresent: 1, late: 1, leftEarly: 1, returned: 1, total: 2 };
  const tableNames = () => Array.from(document.querySelectorAll(".attendance-table tbody .participant-name b")).map((b) => b.textContent);

  it("shows the meeting title, live state and window controls bar", () => {
    render(CompactLiveView);
    expect(document.querySelector(".mc-bar b")!.textContent).toBe("Weekly sync");
    expect(document.querySelector(".mc-bar .live-status")).toBeTruthy();
  });
  it("labels the summary strip with one-letter status initials (en)", () => {
    record.set({ rows, summary: statusSummary });
    render(CompactLiveView);
    const labels = Array.from(document.querySelectorAll(".mc-stats button span")).map((s) => s.textContent);
    expect(labels).toEqual(["Se", "FP", "Lt", "R", "LE", "T"]);
  });
  it("labels the summary strip with one-character Chinese initials", () => {
    uiLanguage.set("zh-CN"); language.set("zh-CN");
    record.set({ rows, summary: statusSummary });
    render(CompactLiveView);
    const labels = Array.from(document.querySelectorAll(".mc-stats button span")).map((s) => s.textContent);
    expect(labels).toEqual(["到", "全", "迟", "返", "退", "总"]);
  });
  it("filters the table when a strip count is clicked, and toggles back", async () => {
    record.set({ rows, summary: statusSummary });
    render(CompactLiveView);
    expect(tableNames()).toEqual(["Ada", "Bea"]);
    await fireEvent.click(screen.getByRole("button", { name: "Late 1" }));
    expect(tableNames()).toEqual(["Bea"]);
    await fireEvent.click(screen.getByRole("button", { name: "Late 1" }));
    expect(tableNames()).toEqual(["Ada", "Bea"]);
  });
  it("shows at most two initial-letter status badges per row plus an overflow count", () => {
    record.set({ rows, summary: statusSummary });
    render(CompactLiveView);
    const bea = Array.from(document.querySelectorAll(".attendance-table tbody tr")).find((tr) => tr.textContent?.includes("Bea"))!;
    expect(bea.querySelectorAll(".badges > *:not(.more-tags)").length).toBe(2);
    expect(bea.querySelector(".more-tags")!.textContent).toBe("+2");
  });
  it("offers Start new record and Capture proof in the ⋯ menu, closing on Escape", async () => {
    render(CompactLiveView);
    expect(screen.queryByRole("button", { name: "Start new record" })).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    expect(screen.getByRole("button", { name: "Start new record" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Capture proof/ })).toBeTruthy();
    await fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: "Start new record" })).toBeNull();
  });
  it("shows a not-in-meeting state", () => {
    meeting.set(null);
    render(CompactLiveView);
    expect(screen.getByText("Not in a meeting")).toBeTruthy();
  });
});
