import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get as read } from "svelte/store";

// api.ts keeps a module-level record cache, so each test loads fresh modules.
let api: typeof import("./api");
let s: typeof import("./stores");
let urls: string[] = [];
let gate: Promise<void> | null = null;

const meetings = [
  { instanceId: "e1", endedAt: 2, mode: "roster" },
  { instanceId: "e2", endedAt: 2, mode: null },
  { instanceId: "e3", endedAt: 2 },
  { instanceId: "live", endedAt: null, mode: "roster" },
];
function respond(body: any) {
  return new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
}

function deferred() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  return { pending, release };
}

beforeEach(async () => {
  vi.resetModules();
  urls = [];
  gate = null;
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    urls.push(url);
    if (url === "/api/meetings") { if (gate) await gate; return respond(meetings); }
    const record = url.match(/^\/api\/meetings\/([^/]+)\/record$/);
    if (record) return respond({ rows: [], summary: { seen: record[1].length } });
    if (url.endsWith("/state")) return respond({ revision: 1, value: { mode: "roster" } });
    return new Response("", { status: 404 });
  }));
  s = await import("./stores");
  api = await import("./api");
});
afterEach(() => vi.unstubAllGlobals());

const recordFetches = () => urls.filter((u) => u.endsWith("/record"));

describe("refresh", () => {
  it("fetches each record once, then only the live one", async () => {
    await api.refresh();
    expect(recordFetches().sort()).toEqual(["/api/meetings/e1/record", "/api/meetings/e2/record", "/api/meetings/e3/record", "/api/meetings/live/record"]);
    expect(read(s.recordCounts)).toEqual({ e1: 2, e2: 2, e3: 2, live: 4 });
    expect(read(s.meeting)?.instanceId).toBe("live");
    urls = [];
    await api.refresh();
    expect(urls.filter((u) => !u.endsWith("/state"))).toEqual(["/api/meetings", "/api/meetings/live/record"]);
  });

  it("refetches a meeting named as changed", async () => {
    await api.refresh();
    urls = [];
    await api.refresh({ changed: ["e2"] });
    expect(recordFetches().sort()).toEqual(["/api/meetings/e2/record", "/api/meetings/live/record"]);
  });

  it("takes attendance modes from the meetings list without per-meeting state requests", async () => {
    await api.refresh();
    expect(read(s.recordModes)).toEqual({ e1: "roster", e2: "generic", e3: "generic", live: "roster" });
    // Only the live meeting's state is loaded (for the Live page's mode switch).
    expect(urls.filter((u) => u.endsWith("/state"))).toEqual(["/api/meetings/live/state"]);
  });

  it("coalesces overlapping calls into at most one follow-up run", async () => {
    let release!: () => void;
    gate = new Promise((r) => (release = r));
    const runs = [api.refresh(), api.refresh({ changed: ["e1"] }), api.refresh({ changed: ["e3"] }), api.refresh()];
    release();
    gate = null;
    await Promise.all(runs);
    expect(urls.filter((u) => u === "/api/meetings")).toHaveLength(2);
  });

  it("runs a follow-up when a plain refresh arrives during a running one", async () => {
    await api.refresh();
    let release!: () => void;
    gate = new Promise((r) => (release = r));
    urls = [];
    const first = api.refresh();
    const second = api.refresh(); // e.g. a websocket "state" message mid-refresh
    release();
    gate = null;
    await Promise.all([first, second]);
    expect(urls.filter((u) => u === "/api/meetings")).toHaveLength(2);
  });
});

describe("group configuration writes", () => {
  it("refreshes configuration and derived live and viewed attendance after an accepted cascade", async () => {
    let activeCode = "A";
    vi.mocked(fetch).mockImplementation(async (input) => {
      const url = String(input);
      urls.push(url);
      if (url.endsWith("/groups/rename")) {
        activeCode = "B";
        return respond({ revisions: { groups: 4, roster: 5, profiles: 6 } });
      }
      if (url === "/api/meetings") return respond(meetings);
      if (url.endsWith("/record")) return respond({ rows: [{ group: activeCode }], summary: { seen: 1 } });
      if (url.endsWith("/state")) return respond({ revision: 1, value: { mode: "roster" } });
      if (url.endsWith("/groups")) return respond({ revision: activeCode === "A" ? 1 : 4, value: [{ code: activeCode, name: "Arts" }] });
      if (url.endsWith("/roster")) return respond({ revision: 5, value: [{ group: activeCode }] });
      if (url.endsWith("/profiles")) return respond({ revision: 6, value: [] });
      return respond({ revision: 0, value: [] });
    });
    await api.refresh();
    await api.loadViewedRecord(meetings[0]);
    urls = [];

    await api.renameRosterGroup({ from: "A", to: "B", expectedRevisions: { groups: 1, roster: 2, profiles: 3 } });
    expect(read(s.configs).groups).toEqual([{ code: "B", name: "Arts" }]);
    expect(read(s.configRevision)).toMatchObject({ groups: 4, roster: 5, profiles: 6 });
    await vi.waitFor(() => expect(read(s.record).rows).toEqual([{ group: "B" }]));
    expect(read(s.viewedRecord).rows).toEqual([{ group: "B" }]);
    expect(recordFetches().sort()).toEqual(["/api/meetings/e1/record", "/api/meetings/e2/record", "/api/meetings/e3/record", "/api/meetings/live/record"]);
  });

  it("preserves the cached record when the server denies a group delete", async () => {
    const request = vi.mocked(fetch).mockResolvedValueOnce(Response.json({ error: "would_widen_profile", profiles: ["p1"] }, { status: 409 }));
    s.record.set({ rows: [{ group: "A" }] });
    await expect(api.deleteRosterGroup({ code: "A", expectedRevisions: { groups: 1, roster: 2, profiles: 3 } }))
      .rejects.toMatchObject({ status: 409, data: { error: "would_widen_profile", profiles: ["p1"] } });
    expect(request).toHaveBeenCalledOnce();
    expect(read(s.record).rows).toEqual([{ group: "A" }]);
  });

  it("publishes cascade revisions promptly and derives archives once for the HTTP and socket signals", async () => {
    let revision = 1;
    const http = deferred();
    const archive = deferred();
    vi.mocked(fetch).mockImplementation(async (input) => {
      const url = String(input);
      urls.push(url);
      if (url === "/api/groups/rename") {
        revision = 2;
        await http.pending;
        return respond({ revisions: { groups: 2, roster: 2, profiles: 2 } });
      }
      if (url === "/api/meetings") return respond(meetings);
      if (url.endsWith("/record")) {
        if (revision === 2 && url.includes("/e1/")) await archive.pending;
        return respond({ rows: [{ group: revision === 1 ? "A" : "B" }], summary: { seen: revision } });
      }
      if (url.endsWith("/roster")) return respond({ revision, value: [{ group: revision === 1 ? "A" : "B" }] });
      return respond({ revision, value: [] });
    });
    await api.loadConfig();
    await api.refresh();
    urls = [];

    const write = api.renameRosterGroup({ from: "A", to: "B", expectedRevisions: { groups: 1, roster: 1, profiles: 1 } });
    const signal = api.reloadGroupConfiguration();
    try {
      await vi.waitFor(() => expect(recordFetches()).toContain("/api/meetings/e1/record"));
      expect(read(s.configRevision)).toMatchObject({ groups: 2, roster: 2, profiles: 2 });
      expect(read(s.configs).roster).toEqual([{ group: "B" }]);
      http.release();
      await write;
    } finally {
      http.release();
      archive.release();
      await Promise.all([write, signal]);
    }
    await vi.waitFor(() => expect(read(s.recordCounts).e1).toBe(2));
    expect(recordFetches().sort()).toEqual(meetings.map(({ instanceId }) => `/api/meetings/${instanceId}/record`).sort());
  });

  it("retains cached attendance when a group CSV changes only its name", async () => {
    let revision = 1;
    const fallback = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, options) => {
      const url = String(input);
      if (url === "/api/config/groups/import/commit") {
        revision = 2;
        return respond({ revisions: { groups: 2, roster: 2, profiles: 2 } });
      }
      if (url === "/api/config/groups") return respond({ revision, value: [{ code: "A", name: revision === 1 ? "Arts" : "Fine Arts" }] });
      if (url.startsWith("/api/config/")) return respond({ revision, value: [] });
      return fallback(input, options);
    });
    await api.loadConfig();
    await api.refresh();
    urls = [];
    await api.commitRosterGroupsCsv({ csv: "code,name\nA,Fine Arts", expectedRevisions: { groups: 1, roster: 1, profiles: 1 } });
    await api.reloadGroupConfiguration();
    expect(read(s.configs).groups).toEqual([{ code: "A", name: "Fine Arts" }]);
    expect(read(s.configRevision)).toMatchObject({ groups: 2, roster: 2, profiles: 2 });
    expect(recordFetches()).toEqual([]);
    await api.refresh();
    expect(recordFetches()).toEqual(["/api/meetings/live/record"]);
  });

  it("keeps newer settings and aliases through an older config read and archive rebuild", async () => {
    const oldRead = deferred();
    const archive = deferred();
    let rosterRevision = 1;
    let pauseRead = false;
    let pauseArchive = false;
    const oldAliases = { revision: 1, value: [{ zoomName: "Old", personId: 1 }] };
    const oldSettings = { revision: 1, value: { exportLanguage: "en" } };
    let aliases = oldAliases;
    let settings = oldSettings;
    vi.mocked(fetch).mockImplementation(async (input, options) => {
      const url = String(input);
      urls.push(url);
      if (url === "/api/meetings") return respond(meetings);
      if (url.endsWith("/record")) {
        const nickname = aliases.value[0].zoomName;
        if (pauseArchive && url.includes("/e1/")) await archive.pending;
        return respond({ rows: [{ nickname }], summary: { seen: 1 } });
      }
      if (url.endsWith("/roster")) {
        return respond({ revision: rosterRevision, value: [{ group: rosterRevision === 1 ? "A" : "B" }] });
      }
      if (url.endsWith("/aliases") || url.endsWith("/settings")) {
        const isAlias = url.endsWith("/aliases");
        if (options?.method === "PUT") {
          const next = { revision: 2, value: JSON.parse(String(options.body)).value };
          if (isAlias) aliases = next;
          else settings = next;
          return respond(next);
        }
        const snapshot = isAlias ? aliases : settings;
        if (pauseRead) await oldRead.pending;
        return respond(snapshot);
      }
      return respond({ revision: 1, value: [] });
    });
    await api.loadConfig();
    await api.refresh();
    pauseRead = true;
    const lateRead = api.loadConfig();
    pauseRead = false;
    pauseArchive = true;
    rosterRevision = 2;
    urls = [];
    const cascade = api.reloadGroupConfiguration();
    try {
      await vi.waitFor(() => expect(recordFetches()).toContain("/api/meetings/e1/record"));
      pauseArchive = false;
      await api.saveConfig("settings", { exportLanguage: "zh" });
      await api.saveConfig("aliases", [{ zoomName: "New", personId: 1 }]);
    } finally {
      oldRead.release();
      archive.release();
      await Promise.all([lateRead, cascade]);
    }
    expect(read(s.configRevision)).toMatchObject({ roster: 2, aliases: 2, settings: 2 });
    expect(read(s.settings).exportLanguage).toBe("zh");
    expect(read(s.configs).aliases).toEqual([{ zoomName: "New", personId: 1 }]);
    await vi.waitFor(() => expect(read(s.record).rows).toEqual([{ nickname: "New" }]));
  });

  it("keeps newer config when older HTTP write responses arrive after a socket refresh", async () => {
    const responses = deferred();
    let revision = 1;
    const older = { aliases: [{ zoomName: "Old", personId: 1 }], settings: { exportLanguage: "en" } };
    const newer = { aliases: [{ zoomName: "New", personId: 1 }], settings: { exportLanguage: "zh" } };
    vi.mocked(fetch).mockImplementation(async (input, options) => {
      const url = String(input);
      if (url === "/api/meetings") return respond([]);
      const key = url.split("/").at(-1) as keyof typeof older;
      if (options?.method === "PUT") {
        await responses.pending;
        return respond({ revision: 2, value: older[key] });
      }
      return respond({ revision, value: (revision === 1 ? older : newer)[key] ?? [] });
    });
    await api.loadConfig();
    const writes = [api.saveConfig("aliases", older.aliases), api.saveConfig("settings", older.settings)];
    revision = 3;
    try {
      await api.reloadGroupConfiguration();
      expect(read(s.settings).exportLanguage).toBe("zh");
      expect(read(s.configs).aliases).toEqual(newer.aliases);
    } finally {
      responses.release();
      await Promise.all(writes);
    }
    expect(read(s.configRevision)).toMatchObject({ aliases: 3, settings: 3 });
    expect(read(s.configs)).toMatchObject(newer);
    expect(read(s.settings).exportLanguage).toBe("zh");
  });

  it("includes the configured names and codes in both localized seed requests", async () => {
    const request = vi.mocked(fetch);
    const fallback = request.getMockImplementation()!;
    request.mockImplementation((input, options) => String(input) === "/api/config/example-data"
      ? Promise.resolve(respond({}))
      : fallback(input, options));
    s.language.set("en");
    await api.loadExampleData();
    s.language.set("zh-Hans");
    await api.loadExampleDataQuiet();
    const [english, chinese] = request.mock.calls.filter(([url]) => url === "/api/config/example-data")
      .map(([, options]) => JSON.parse(String(options?.body)));

    expect(english.rosterGroups).toHaveLength(6);
    expect(english.rosterGroups[0]).toEqual({ code: "STAFF-ADM", name: "Administrative staff" });
    expect(english.profiles[0].includedSubgroups).toEqual(["STAFF-*"]);
    expect(english.profiles[1].includedSubgroups).toEqual(["STAFF-TCH", "STU-*"]);
    expect(chinese.rosterGroups).toHaveLength(6);
    expect(chinese.rosterGroups[0]).toEqual({ code: "员工-行政", name: "行政人员（校长室、教务处、财务）" });
    expect(chinese.profiles[0].includedSubgroups).toEqual(["员工-*"]);
    for (const bundle of [english, chinese]) {
      expect(new Set(bundle.roster.map((person: { group: string }) => person.group)))
        .toEqual(new Set(bundle.rosterGroups.map((group: { code: string }) => group.code)));
    }
  });
});
