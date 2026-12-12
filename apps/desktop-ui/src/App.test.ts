// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, waitFor } from "@testing-library/svelte";
import { get } from "svelte/store";
import App from "./App.svelte";
import { loadConfig, loadViewedRecord, refresh } from "./lib/api";
import { configs, configRevision, connected, page, record, recordCounts, viewedRecord } from "./lib/stores";

class Bridge {
  static current: Bridge;
  onopen?: () => void;
  onclose?: () => void;
  onerror?: () => void;
  onmessage?: (event: { data: string }) => void;
  send = vi.fn();
  close = vi.fn();

  constructor(readonly url: string) { Bridge.current = this; }
  receive(payload: object) { this.onmessage?.({ data: JSON.stringify(payload) }); }
}

function deferred() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  return { pending, release };
}

afterEach(() => { cleanup(); vi.useRealTimers(); vi.unstubAllGlobals(); });

it("subscribes to the exact configuration event and updates live, viewed, and cached records without publishing stale responses", async () => {
  const archived = { instanceId: "archived", endedAt: 2 };
  const other = { instanceId: "other", endedAt: 3 };
  const live = { instanceId: "live", endedAt: null };
  const viewedGate = deferred();
  const cachedGate = deferred();
  const configGate = deferred();
  const updateGate = deferred();
  let oldViewedStarted = false;
  let oldCachedStarted = false;
  let oldConfigStarted = false;
  let updateStarted = false;
  let delayOld = false;
  let revision = 1;
  const fetchMock = vi.fn(async (url: string) => {
    const version = revision;
    const code = version === 1 ? "A" : "B";
    if (url === "/api/meetings") return Response.json([archived, other, live]);
    if (url === "/api/config/groups") {
      if (version === 1 && delayOld) { oldConfigStarted = true; await configGate.pending; }
      return Response.json({ revision: version, value: [{ code, name: "Arts" }] });
    }
    if (url === "/api/config/roster") return Response.json({ revision: version, value: [{ group: code }] });
    if (url.startsWith("/api/config/")) return Response.json({ revision: version, value: [] });
    if (url.endsWith("/state")) return Response.json({ revision: 1, value: { mode: "roster" } });
    if (url.endsWith("/events")) return Response.json([]);
    if (url.endsWith("/record")) {
      if (version === 1 && delayOld && url.includes("/archived/")) { oldViewedStarted = true; await viewedGate.pending; }
      if (version === 1 && delayOld && url.includes("/other/")) { oldCachedStarted = true; await cachedGate.pending; }
      if (version === 2 && url.includes("/other/")) { updateStarted = true; await updateGate.pending; }
      return Response.json({ rows: [{ group: code }], summary: { seen: version } });
    }
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("WebSocket", Bridge);
  page.set("configuration");
  render(App);
  const bridge = Bridge.current;
  expect(bridge.url).toMatch(/\/bridge$/);
  bridge.onopen?.();
  expect(bridge.send).toHaveBeenCalledExactlyOnceWith('{"type":"subscribe"}');
  await waitFor(() => expect(get(recordCounts)).toEqual({ archived: 1, other: 1, live: 1 }));
  expect(get(configs).groups).toEqual([{ code: "A", name: "Arts" }]);

  delayOld = true;
  const viewing = loadViewedRecord(archived);
  const oldRefresh = refresh({ changed: ["other"] });
  const oldConfig = loadConfig();
  try {
    await waitFor(() => expect(oldViewedStarted && oldCachedStarted && oldConfigStarted).toBe(true));
    revision = 2;
    fetchMock.mockClear();
    bridge.receive({ type: "config_changed", revision: 2 });
    bridge.receive({ type: "configuration_changed" });
    expect(fetchMock).not.toHaveBeenCalled();

    bridge.receive({ type: "config_changed" });
    await waitFor(() => expect(updateStarted).toBe(true));
    expect(get(configs).groups[0].code).toBe("B");
    expect(get(record).rows).toEqual([{ group: "A" }]);
    updateGate.release();
    await waitFor(() => expect(get(recordCounts)).toEqual({ archived: 2, other: 2, live: 2 }));
    expect(get(configs).roster).toEqual([{ group: "B" }]);
    expect(get(configs).groups).toEqual([{ code: "B", name: "Arts" }]);
    expect(get(record).rows).toEqual([{ group: "B" }]);
    expect(get(viewedRecord)).toMatchObject({ rows: [{ group: "B" }], loading: false });
  } finally {
    updateGate.release();
    viewedGate.release();
    cachedGate.release();
    configGate.release();
    await Promise.all([viewing, oldRefresh, oldConfig]);
  }
  expect(get(recordCounts)).toEqual({ archived: 2, other: 2, live: 2 });
  expect(get(configs).groups[0].code).toBe("B");
  expect(get(viewedRecord).rows).toEqual([{ group: "B" }]);
  expect(fetchMock.mock.calls.filter(([url]) => url.endsWith("/record")).map(([url]) => url).sort()).toEqual([
    "/api/meetings/archived/record", "/api/meetings/live/record", "/api/meetings/other/record",
  ]);
});

it("catches config commits between startup and subscribe and across a dropped socket", async () => {
  let revision = 10;
  const fetchMock = vi.fn(async (url: string) => {
    if (url === "/api/config/groups") return Response.json({ revision, value: [{ code: "A", name: `Name ${revision}` }] });
    if (url.startsWith("/api/config/")) return Response.json({ revision: 10, value: [] });
    if (url === "/api/meetings") return Response.json([]);
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("WebSocket", Bridge);
  page.set("configuration");
  const app = render(App);
  const first = Bridge.current;
  await waitFor(() => expect(get(configRevision).groups).toBe(10));

  revision = 11;
  first.onopen?.();
  first.receive({ type: "config_changed" });
  await waitFor(() => expect(get(configs).groups[0].name).toBe("Name 11"));
  expect(first.send).toHaveBeenCalledExactlyOnceWith('{"type":"subscribe"}');

  vi.useFakeTimers();
  first.onclose?.();
  expect(get(connected)).toBe(false);
  revision = 12;
  first.receive({ type: "config_changed" });
  expect(get(configRevision).groups).toBe(11);
  await vi.advanceTimersByTimeAsync(4_000);
  const second = Bridge.current;
  expect(second).not.toBe(first);
  second.onopen?.();
  second.receive({ type: "config_changed" });
  await vi.waitFor(() => expect(get(configs).groups[0].name).toBe("Name 12"));
  expect(second.send).toHaveBeenCalledExactlyOnceWith('{"type":"subscribe"}');
  expect(get(connected)).toBe(true);

  second.onerror?.();
  app.unmount();
  await vi.advanceTimersByTimeAsync(30_000);
  expect(Bridge.current).toBe(second);
  expect(second.close).toHaveBeenCalledOnce();
  expect(get(connected)).toBe(false);
});
