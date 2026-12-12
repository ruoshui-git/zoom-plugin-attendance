import { get as read } from "svelte/store";
import { getExampleConfigBundle } from "./example-config-data";
import { setUiLanguage } from "./i18n-core";
import type { RosterGroup } from "./models";
import * as s from "./stores";
import { t, confirmDialog } from "./ui";
import { toast } from "./toast";

const value = <T>(store: {
  subscribe: (run: (value: T) => void) => () => void;
}) => read(store);
const set = (store: any, next: any) => store.set(next);
type DataTarget = "live" | "viewed";
let viewedRequest = 0;
let viewedRecordRequest = 0;
const recordCache = new Map<string, any>();
let refreshRun: Promise<void> | null = null;
let queuedChanged = new Set<string>();
let refreshQueued = false;
let recordReads = new AbortController();
let configurationRefresh: Promise<void> | null = null;
const configKeys = ["roster", "aliases", "profiles", "settings", "groups"] as const;
const recordConfigKeys = new Set<string>(["roster", "aliases", "profiles"]);
type ConfigDocument = { revision: number; value: any };
type ConfigDocuments = Record<string, ConfigDocument>;
function storesFor(target: DataTarget = "live") {
  return target === "viewed"
    ? { meeting: s.viewedMeeting, record: s.viewedRecord, state: s.viewedState, revision: s.viewedStateRevision, events: s.viewedEvents }
    : { meeting: s.meeting, record: s.record, state: s.stateValue, revision: s.stateRevision, events: s.recordEvents };
}

export async function get(path: string, signal?: AbortSignal) {
  const response = await (signal ? fetch(path, { signal }) : fetch(path));
  if (!response.ok) throw Error(`${response.status}`);
  return response.json();
}

export type GroupRevisions = Record<"groups" | "roster" | "profiles", number>;
export type GroupMutationResult = { revisions: GroupRevisions };
export type RenameGroupRequest = { from: string; to: string; name?: string; expectedRevisions: GroupRevisions };
export type DeleteGroupRequest = { code: string; expectedRevisions: GroupRevisions };
export type GroupCsvSource = { csv: string; csvBytes?: never } | { csvBytes: number[]; csv?: never };
export type GroupCsvDeleteImpact = {
  total: number;
  inactive: number;
  affected: {
    id: string;
    name: string;
    scope: boolean;
    sort: boolean;
    losses: { field: "includedSubgroups" | "groupSortOrder"; token: string }[];
  }[];
};
export type GroupCsvChange = {
  row: number;
  code: string;
  before: RosterGroup | null;
  after: RosterGroup | null;
  notes: string;
} & ({ action: "Delete"; impact: GroupCsvDeleteImpact } | { action: "Add" | "Update" | "Reject" });
export type GroupCsvPreview = { expectedRevisions: GroupRevisions; value: RosterGroup[]; changes: GroupCsvChange[] };
export type GroupCsvCommit = GroupCsvSource & { expectedRevisions: GroupRevisions };
export type GroupConflict =
  | { error: "stale_revision"; key: keyof GroupRevisions; revision: number }
  | { error: "code_conflict" }
  | { error: "would_widen_profile"; profiles: string[] };

export class GroupApiError extends Error {
  constructor(readonly status: number, readonly data: GroupConflict | { error?: string; message?: string }) {
    super(("message" in data && data.message) || data.error || String(status));
  }
}

async function postGroups<T>(path: string, body: object): Promise<T> {
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw new GroupApiError(response.status, await response.json().catch(() => ({})));
  return response.json();
}

export function getRosterGroups(): Promise<{ revision: number; value: RosterGroup[] }> {
  return get("/api/config/groups");
}

export function saveRosterGroups(groups: RosterGroup[], revision?: number): Promise<void> {
  return saveConfig("groups", groups, revision);
}

async function mutateGroups(path: string, body: object): Promise<GroupMutationResult> {
  const result = await postGroups<GroupMutationResult>(path, body);
  const current = value(s.configRevision);
  if (Object.entries(result.revisions).some(([key, revision]) => (current[key] ?? -1) < revision)) {
    await loadConfig();
  }
  return result;
}

export function renameRosterGroup(body: RenameGroupRequest): Promise<GroupMutationResult> {
  return mutateGroups("/api/groups/rename", body);
}

export function deleteRosterGroup(body: DeleteGroupRequest): Promise<GroupMutationResult> {
  return mutateGroups("/api/groups/delete", body);
}

export function previewRosterGroupsCsv(body: GroupCsvSource): Promise<GroupCsvPreview> {
  return postGroups("/api/config/groups/import/preview", body);
}

export function commitRosterGroupsCsv(body: GroupCsvCommit): Promise<GroupMutationResult> {
  return mutateGroups("/api/config/groups/import/commit", body);
}

export function rosterGroupsCsvExportUrl(language: string): string {
  return `/api/config/groups/export?language=${language.startsWith("zh") ? "zh" : "en"}`;
}
export async function startNewRecord() {
  const response = await fetch("/api/live/new-record", { method: "POST" });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Error(data.error === "no_active_meeting" ? t("没有进行中的会议记录", "No meeting record is active") : data.error || `${response.status}`);
  return data;
}
export async function loadViewedRecord(meeting: s.Meeting) {
  const token = ++viewedRequest;
  const recordToken = ++viewedRecordRequest;
  const signal = recordReads.signal;
  set(s.viewedMeeting, meeting);
  set(s.viewedRecord, { rows: [], summary: {}, loading: true });
  set(s.viewedState, { mode: "generic", reconciliationDecisions: [], manualSnapshots: [], raiseHandEntries: [], raiseHandCaptures: [] });
  set(s.viewedStateRevision, 0);
  set(s.viewedEvents, []);
  const safe = async (path: string, fallback: any, signal?: AbortSignal) => { try { return await get(path, signal); } catch { return fallback; } };
  const [record, state, events] = await Promise.all([
    safe(`/api/meetings/${meeting.instanceId}/record`, { rows: [], summary: {} }, signal),
    safe(`/api/meetings/${meeting.instanceId}/state`, { value: {} }),
    safe(`/api/meetings/${meeting.instanceId}/events`, []),
  ]);
  if (token !== viewedRequest || value(s.viewedMeeting)?.instanceId !== meeting.instanceId) return;
  setViewedState(state);
  set(s.viewedEvents, events);
  if (recordToken === viewedRecordRequest && !signal.aborted) set(s.viewedRecord, { ...record, loading: false });
}
// Applies a GET /state response to the viewed-record stores (revision included, so a
// later saveRecordState(..., "viewed") is not rejected as a conflict).
function setViewedState(data: any) {
  const state = { mode: "generic", manualSnapshots: [], raiseHandEntries: [], raiseHandCaptures: [], ...(data?.value || {}) };
  if (!state.reconciliationDecisions) state.reconciliationDecisions = state.decisions || [];
  set(s.viewedStateRevision, data?.revision ?? 0);
  set(s.viewedState, state);
}
export function refresh(options: { changed?: string[] } = {}): Promise<void> {
  for (const id of options.changed || []) queuedChanged.add(id);
  if (refreshRun) { refreshQueued = true; return refreshRun; }
  refreshRun = (async () => {
    do {
      const changed = queuedChanged;
      queuedChanged = new Set();
      refreshQueued = false;
      while (configurationRefresh) await configurationRefresh;
      await refreshOnce(changed);
    } while (refreshQueued || queuedChanged.size);
  })().finally(() => { refreshRun = null; refreshQueued = false; });
  return refreshRun;
}
async function refreshOnce(changed: Set<string>, rebuildForConfig = false) {
  const signal = recordReads.signal;
  try {
    const meetingsResponse = await get("/api/meetings", signal).catch(() => null);
    if (signal.aborted) return;
    if (!Array.isArray(meetingsResponse) && !rebuildForConfig) return;
    const list: s.Meeting[] = Array.isArray(meetingsResponse) ? meetingsResponse : value(s.meetings);
    set(s.meetings, list);

    const live = value(s.meeting) || list.find((item) => !item.endedAt);
    const viewed = rebuildForConfig ? value(s.viewedMeeting) : null;
    const viewedToken = viewedRequest;
    const viewedRecordToken = viewed ? ++viewedRecordRequest : viewedRecordRequest;
    const ids = new Set(list.map((item) => item.instanceId));
    const neededIds = new Set(list.filter((item) => !recordCache.has(item.instanceId) || !item.endedAt || changed.has(item.instanceId))
      .map((item) => item.instanceId));
    if (live && !ids.has(live.instanceId)) neededIds.add(live.instanceId);
    if (viewed) neededIds.add(viewed.instanceId);
    const need = [...neededIds];
    const fetched = new Map<string, any>();
    let cursor = 0;
    await Promise.all(Array.from({ length: Math.min(4, need.length) }, async () => {
      while (cursor < need.length && !signal.aborted) {
        const id = need[cursor++];
        try { fetched.set(id, await get(`/api/meetings/${id}/record`, signal)); }
        catch { /* Leave failed records uncached so a later refresh can retry them. */ }
      }
    }));
    if (signal.aborted) return;
    for (const id of recordCache.keys()) if (!ids.has(id)) recordCache.delete(id);
    for (const [id, record] of fetched) if (ids.has(id)) recordCache.set(id, record);
    const stats: [string, number, string][] = list.map((item) => [item.instanceId, Number(recordCache.get(item.instanceId)?.summary?.seen ?? recordCache.get(item.instanceId)?.summary?.fullPresent) || 0, item.mode || "generic"]);
    set(
      s.recordCounts,
      Object.fromEntries(stats.map(([id, count]) => [id, count])),
    );
    set(
      s.recordModes,
      Object.fromEntries(stats.map(([id, , recordMode]) => [id, recordMode])),
    );
    const active = value(s.meeting);
    const activeId = active?.instanceId ?? live?.instanceId;
    const liveRecord = fetched.get(activeId) || recordCache.get(activeId);
    if (!active && live) set(s.meeting, live);
    if (liveRecord) set(s.record, liveRecord);
    if (viewed && viewedToken === viewedRequest && viewedRecordToken === viewedRecordRequest && value(s.viewedMeeting)?.instanceId === viewed.instanceId) {
      const updated = fetched.get(viewed.instanceId);
      if (updated) set(s.viewedRecord, { ...updated, loading: false });
      else if (value(s.viewedRecord).loading) set(s.viewedRecord, { rows: [], summary: {}, loading: false });
    }
    if (!active && live) await loadState("live");
  } catch {}
}
function invalidateRecord(id?: string) { if (id) recordCache.delete(id); }

function rebuildRecordsForConfig() {
  recordReads.abort();
  recordReads = new AbortController();
  recordCache.clear();
  const pending = refreshOnce(new Set(), true).finally(() => {
    if (configurationRefresh === pending) configurationRefresh = null;
  });
  configurationRefresh = pending;
}

async function readConfig(committed: ConfigDocuments = {}) {
  const documents = { ...committed };
  await Promise.all(configKeys.map(async (key) => {
    try {
      const data: ConfigDocument = key === "groups" ? await getRosterGroups() : await get(`/api/config/${key}`);
      if (Number.isInteger(data?.revision) && data.revision > (documents[key]?.revision ?? -1)) documents[key] = data;
    } catch { /* Keep the last accepted document if this read failed. */ }
  }));
  return documents;
}
export async function loadConfig() {
  applyConfig(await readConfig());
}
export const reloadGroupConfiguration = loadConfig;

let savedSettingsSnapshot: any = { ...value(s.settings) };

function applyConfig(documents: ConfigDocuments): boolean {
  const configs = { ...value(s.configs) };
  const revisions = { ...value(s.configRevision) };
  let accepted = false;
  let deriveRecords = false;
  for (const [key, document] of Object.entries(documents)) {
    if (!Number.isInteger(document?.revision) || document.revision <= (revisions[key] ?? -1)) continue;
    // An atomic group commit can bump unchanged roster and profile revisions.
    if (recordConfigKeys.has(key) && (configs[key] !== undefined || refreshRun || recordCache.size || value(s.viewedMeeting))
      && JSON.stringify(configs[key]) !== JSON.stringify(document.value)) deriveRecords = true;
    configs[key] = document.value;
    revisions[key] = document.revision;
    accepted = true;
    if (key === "settings") {
      // An uninitialized settings doc is stored as [].
      const stored = document.value;
      savedSettingsSnapshot = {
        exportLanguage: "en", filterDefaultsClosed: false,
        ...(stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {}),
      };
      set(s.settings, { ...savedSettingsSnapshot });
    }
  }
  if (!accepted) return false;
  set(s.configs, configs);
  set(s.configRevision, revisions);
  if (deriveRecords) rebuildRecordsForConfig();
  return deriveRecords;
}
export async function saveConfig(key: string, next: any, expectedRevision?: number) {
  const revisions = value(s.configRevision);
  const response = await fetch(`/api/config/${key}`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ revision: expectedRevision ?? revisions[key] ?? 0, value: next }),
  });
  if (response.status === 409) {
    if (key === "groups") throw new GroupApiError(409, await response.json().catch(() => ({ error: "stale_revision" })));
    await loadConfig();
    throw Error(t("数据已被其他窗口修改，请重试。", "Data changed in another window. Please retry."));
  }
  if (!response.ok) throw Error(await response.text());
  const documents = { [key]: await response.json() };
  // These writes may also update groups or remove aliases. Read them before publishing the batch.
  applyConfig(key === "roster" || key === "profiles" ? await readConfig(documents) : documents);
}
export async function saveSettings() {
  try {
    // Compare with defaults applied: a missing value and its default are the same setting.
    const norm = (x: any) => ({ exportLanguage: x?.exportLanguage || "en", filterDefaultsClosed: !!x?.filterDefaultsClosed });
    const before = norm(savedSettingsSnapshot || value(s.settings));
    await saveConfig("settings", value(s.settings));
    const current = value(s.settings); const settings = norm(current);
    if (before.exportLanguage !== settings.exportLanguage) toast.success(settings.exportLanguage === "zh" ? t("导出语言已设置为中文。", "Export language set to Chinese.") : t("导出语言已设置为英文。", "Export language set to English."));
    if (before.filterDefaultsClosed !== settings.filterDefaultsClosed) toast.success(settings.filterDefaultsClosed ? t("筛选器默认关闭。", "Filters default to closed.") : t("筛选器默认打开。", "Filters default to open."));
  } catch (error: any) {
    toast.error(`${t("保存失败：", "Save failed: ")}${error.message}`);
  }
}
export function download(filename: string, data: string) {
  const anchor = document.createElement("a");
  anchor.href = URL.createObjectURL(
    new Blob([data], { type: "application/json;charset=utf-8" }),
  );
  anchor.download = filename;
  anchor.click();
  URL.revokeObjectURL(anchor.href);
}
export async function downloadBackup() {
  try { download("attendflow-backup-v3.json", JSON.stringify(await get("/api/backup"), null, 2)); toast.success(t("完整备份已导出：attendflow-backup-v3.json", "Full app backup exported: attendflow-backup-v3.json")); }
  catch (error: any) { toast.error(`${t("导出备份失败：", "Backup export failed: ")}${error.message}`); throw error; }
}
export async function exportRecords(ids: string[] = []) {
  const data = await get("/api/records/export");
  const records = (data.records || []).filter(
    (item: any) => !ids.length || ids.includes(item.meeting.instanceId),
  );
  download(
    "attendflow-records.json",
    JSON.stringify({ version: 3, records }, null, 2),
  );
}
export async function exportOne(kind: string, target: DataTarget = "live") {
  const targetStores = storesFor(target);
  const active = value(targetStores.meeting);
  if (!active) return;
  const settings = value(s.settings);
  const response = await fetch(
    `/api/meetings/${active.instanceId}/export?kind=${kind}&language=${settings.exportLanguage === "zh" ? "zh-CN" : "en"}`,
  );
  if (!response.ok) throw Error(await response.text());
  const blob = await response.blob();
  const filename =
    response.headers
      .get("content-disposition")
      ?.match(/filename="([^"]+)"/)?.[1] || `session.${kind}`;
  const anchor = document.createElement("a");
  anchor.href = URL.createObjectURL(blob);
  anchor.download = filename;
  anchor.click();
  URL.revokeObjectURL(anchor.href);
  if (target === "live") { await loadState("live"); invalidateRecord(active.instanceId); await refresh({ changed: [active.instanceId] }); }
}
export async function exportAll(target: DataTarget = "live") {
  for (const kind of ["json", "summary", "manual"]) await exportOne(kind, target);
}
export async function deleteRecords(ids: string[], target: DataTarget = "live") {
  if (!ids.length) return;
  const response = await fetch("/api/records/delete", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ instanceIds: ids }),
  });
  if (!response.ok) {
    const reason = await response.text().catch(() => "");
    throw Error(reason || t("无法删除正在进行的会议。", "Active meetings cannot be deleted."));
  }
  set(s.selectedRecords, []);
  // Clear only what was actually deleted (the live meeting is never deletable).
  const deleted = new Set(ids.map(String));
  if (target === "viewed" || deleted.has(String(value(s.viewedMeeting)?.instanceId))) { set(s.viewedMeeting, null); set(s.viewedRecord, { rows: [], summary: {}, loading: false }); }
  if (deleted.has(String(value(s.meeting)?.instanceId))) set(s.meeting, null);
  ids.forEach(invalidateRecord); await refresh({ changed: ids });
  return await response.json().catch(() => ({}));
}
export async function previewRecordImport(eventOrData: Event | unknown) {
  let data: unknown;
  try {
    if (eventOrData instanceof Event) {
      const input = eventOrData.currentTarget as HTMLInputElement;
      const files = Array.from(input.files || []);
      if (!files.length) return;
      const bundles = await Promise.all(files.map(async (file) => {
        const parsed = JSON.parse(await file.text());
        return Array.isArray(parsed) ? parsed : parsed.records || parsed.sessions || [parsed];
      }));
      data = bundles.flat();
    } else data = eventOrData;
    const response = await fetch("/api/records/import/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(data),
    });
    const preview = await response.json();
    if (!response.ok) throw Error(preview.message || t("预览失败", "Preview failed"));
    set(s.recordImportPreview, preview);
  } catch (error: any) {
    throw error;
  } finally { if (eventOrData instanceof Event) (eventOrData.currentTarget as HTMLInputElement).value = ""; }
}
export async function commitRecordImport() {
  const preview = value(s.recordImportPreview);
  const response = await fetch("/api/records/import/commit", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(preview),
  });
  if (!response.ok) {
    const message = await response.json().catch(() => ({}));
    throw Error(message.message || t("导入失败", "Import failed"));
  }
  set(s.recordImportPreview, null);
  const imported = (await response.clone().json().catch(() => ({}))).imported;
  toast.success(t(`成功导入 ${imported ?? preview?.plans?.length ?? 0} 份考勤记录。`, `Imported ${imported ?? preview?.plans?.length ?? 0} attendance record(s).`));
  await refresh({ changed: (preview?.plans || []).map((x: any) => x.value?.meeting?.instanceId).filter(Boolean) });
}
export async function loadExampleData() {
  const language = value(s.language);
  const configs = value(s.configs);
  const bundle = getExampleConfigBundle(language.startsWith("zh") ? "zh-CN" : "en");
  const roster = configs.roster || [];
  let nextId =
    Math.max(0, ...roster.map((person: any) => Number(person.personId) || 0)) +
    1;
  const idMap = new Map<string, number>();
  const exampleRoster = bundle.rosterPeople.map((person) => {
    const personId = nextId++;
    idMap.set(person.key, personId);
    return {
      personId,
      canonicalName: person.canonicalName,
      pinyin: person.pinyin,
      group: person.group,
      active: person.active,
    };
  });
  const aliases = bundle.aliasMappings.map((alias) => ({
    zoomName: alias.zoomName,
    personId: idMap.get(alias.personKey),
    notes: alias.notes || "",
  }));
  const profiles = bundle.profiles.map(
    ({ specialParticipants, blacklist, ...profile }) => profile,
  );
  const response = await fetch("/api/config/example-data", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ roster: exampleRoster, aliases, profiles, rosterGroups: bundle.rosterGroups }),
  });
  const data = await response.json();
  if (!response.ok) {
    toast.error(
      t(
        "示例数据冲突，未添加任何数据：",
        "Example data conflict; nothing was added: ",
      ) + (data.message || ""),
    );
    return;
  }
  await reloadGroupConfiguration();
  toast.success(
    t(
      "已导入示例数据。",
      "Example roster, groups, aliases, and four profiles loaded.",
    ),
  );
}
export async function addConfig() {
  const configTab = value(s.configTab);
  const configs = value(s.configs);
  let item: any = {};
  if (configTab === "roster")
    item = {
      personId: Date.now(),
      canonicalName: "",
      pinyin: "",
      group: "",
      active: true,
    };
  if (configTab === "aliases") item = { zoomName: "", personId: 0 };
  if (configTab === "profiles")
    item = {
      id: `profile-${Date.now()}`,
      name: "",
      description: "",
      includedSubgroups: ["*"],
      lateAfterMinutes: 10,
      returnWindowMinutes: 8,
      meetingIds: [],
      topicKeywords: [],
      groupSortOrder: [],
      active: true,
    };
  const label =
    configTab === "roster"
      ? "canonicalName"
      : configTab === "aliases"
        ? "zoomName"
        : "name";
  const name = prompt(t("请输入名称", "Enter name"));
  if (!name) return;
  item[label] = name;
  try {
    await saveConfig(configTab, [...(configs[configTab] || []), item]);
  } catch (error: any) {
    toast.error(error.message);
  }
}
export async function editConfig(index: number, item: any) {
  const configTab = value(s.configTab);
  const label =
    configTab === "roster"
      ? "canonicalName"
      : configTab === "aliases"
        ? "zoomName"
        : "name";
  const name = prompt(t("编辑名称", "Edit name"), item[label] || "");
  if (name === null) return;
  const next = [...(value(s.configs)[configTab] || [])];
  next[index] = { ...item, [label]: name };
  try {
    await saveConfig(configTab, next);
  } catch (error: any) {
    toast.error(error.message);
  }
}
export async function removeConfig(index: number) {
  if (!(await confirmDialog({ title: t("删除配置", "Delete Configuration"), message: t("确定删除此项目？", "Delete this item?"), destructive: true }))) return;
  const configTab = value(s.configTab);
  const next = [...(value(s.configs)[configTab] || [])];
  next.splice(index, 1);
  try {
    await saveConfig(configTab, next);
  } catch (error: any) {
    toast.error(error.message);
  }
}
export async function loadState(target: DataTarget = "live") {
  const stores = storesFor(target);
  const active = value(stores.meeting);
  if (!active) return;
  try {
    const data = await get(`/api/meetings/${active.instanceId}/state`);
    const state = data.value;
    if (!state.reconciliationDecisions)
      state.reconciliationDecisions = state.decisions || [];
    if (value(stores.meeting)?.instanceId !== active.instanceId) return;
    set(stores.revision, data.revision);
    set(stores.state, state);
    if (target === "live") set(s.mode, state.mode || "generic");
  } catch {}
}
export async function loadRecordEvents(target: DataTarget = "live") {
  const stores = storesFor(target);
  const active = value(stores.meeting);
  if (!active) return;
  try {
    const events = await get(`/api/meetings/${active.instanceId}/events`);
    if (value(stores.meeting)?.instanceId === active.instanceId) set(stores.events, events);
  } catch {
    set(stores.events, []);
  }
}
export async function refreshViewedRecord(instanceId: string) {
  if (value(s.viewedMeeting)?.instanceId !== instanceId) return;
  const token = viewedRequest;
  const recordToken = ++viewedRecordRequest;
  const signal = recordReads.signal;
  const [record, state, events] = await Promise.all([
    get(`/api/meetings/${instanceId}/record`, signal).catch(() => null),
    get(`/api/meetings/${instanceId}/state`).catch(() => null),
    get(`/api/meetings/${instanceId}/events`).catch(() => null),
  ]);
  if (token !== viewedRequest || value(s.viewedMeeting)?.instanceId !== instanceId) return;
  if (state) setViewedState(state);
  if (events) set(s.viewedEvents, events);
  if (recordToken === viewedRecordRequest && !signal.aborted) {
    if (record) set(s.viewedRecord, { ...record, loading: false });
    else if (value(s.viewedRecord).loading) set(s.viewedRecord, { rows: [], summary: {}, loading: false });
  }
}
export function currentUsers() {
  const users = new Map<string, any>();
  for (const event of value(s.recordEvents)) {
    if (event.kind === "users") {
      if (event.action === "sync_all") users.clear();
      for (const user of event.users || []) {
        const id = String(user.userId);
        if (event.action === "left") users.delete(id);
        else users.set(id, { ...users.get(id), ...user });
      }
    } else if (event.kind === "hand") {
      const id = String(event.userId);
      if (users.has(id))
        users.set(id, { ...users.get(id), raisedHand: !!event.raised });
    }
  }
  return [...users.values()];
}
export async function saveRecordState(patch: any, target: DataTarget = "live") {
  const stores = storesFor(target);
  const active = value(stores.meeting);
  if (!active) return;
  const response = await fetch(`/api/meetings/${active.instanceId}/state`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      revision: value(stores.revision),
      value: { ...value(stores.state), ...patch },
    }),
  });
  if (response.status === 409) {
    await loadState(target);
    throw Error(t("保存失败：数据已被其他窗口修改，请重试。", "Save failed: data changed in another window. Please retry."));
  }
  if (!response.ok) throw Error(await response.text());
  const data = await response.json();
  if (value(stores.meeting)?.instanceId !== active.instanceId) return;
  set(stores.revision, data.revision);
  set(stores.state, data.value);
  // Mode/decision changes alter the record (and its count in the Records list) for either target.
  invalidateRecord(active.instanceId); await refresh({ changed: [active.instanceId] });
}
/** One participant of a manual attendance capture, including the camera state at capture time. */
export function manualSnapshotParticipant(user: any, rows: any[]) {
  const row = rows.find((item: any) => item.zoomNames?.includes(user.name) || item.zoomName === user.name);
  return {
    participantUUID: String(user.userId),
    screenName: user.name,
    screenNamePinyin: row?.pinyin || "",
    role: user.host ? "host" : "participant",
    location: user.waitingRoom ? "waiting-room" : "meeting",
    sessionParticipantId: row?.sessionParticipantId,
    matchedPersonId: row?.personId,
    matchedCanonicalName: row?.canonicalName,
    matchStatus: row?.matchStatus || "not-applicable",
    ...(typeof user.videoOn === "boolean" ? { videoOn: user.videoOn } : {}),
  };
}

export async function captureManual() {
  const active = value(s.meeting);
  if (!active) throw Error(t("没有活动会议", "No active meeting"));
  const record = value(s.record);
  const participants = currentUsers().map((user: any) => manualSnapshotParticipant(user, record.rows || []));
  const snapshot = {
    id: `manual-${Date.now()}`,
    timestamp: new Date().toISOString(),
    participants,
  };
  await saveRecordState({ manualSnapshots: [...(value(s.stateValue).manualSnapshots || []), snapshot] });
  return { timestamp: snapshot.timestamp, count: participants.length };
}
export async function captureHands() {
  const active = value(s.meeting);
  if (!active) throw Error(t("没有活动会议", "No active meeting"));
  const raised = currentUsers().filter(
    (user: any) => user.raisedHand || user.raised_hand,
  );
  if (!raised.length) return false;
  const capture = {
    id: `hands-${Date.now()}`,
    timestamp: new Date().toISOString(),
    participantUUIDs: raised.map((user: any) => String(user.userId)),
    screenNames: raised.map((user: any) => user.name || "Unknown"),
    totalCount: raised.length,
  };
  await saveRecordState({ raiseHandCaptures: [...(value(s.stateValue).raiseHandCaptures || []), capture] });
  return true;
}
/** Saves meeting-state changes; resolves true when saved, false when the save failed. */
export async function applyOverrides(patch: any = value(s.stagedState)): Promise<boolean> {
  const active = value(s.meeting);
  if (!active) return false;
  const response = await fetch(`/api/meetings/${active.instanceId}/state`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      revision: value(s.stateRevision),
      value: { ...value(s.stateValue), ...patch },
    }),
  });
  if (!response.ok) {
    await loadState();
    return false;
  }
  const data = await response.json();
  set(s.stateRevision, data.revision);
  set(s.stateValue, data.value);
  set(s.stagedState, {});
  invalidateRecord(active.instanceId); await refresh({ changed: [active.instanceId] });
  return true;
}
export async function saveDecision(decision: any, revertId?: string) {
  const active = value(s.meeting);
  if (!active) throw Error(t("没有活动会议", "No active meeting"));
  for (let attempt = 0; attempt < 2; attempt++) {
    const state = value(s.stateValue);
    const revisions = value(s.configRevision);
    const body: any = {
      revision: value(s.stateRevision),
      aliasesRevision: revisions.aliases || 0,
      value: {
        ...state,
        reconciliationDecisions: [...(state.reconciliationDecisions || [])],
      },
    };
    if (revertId) body.revertId = revertId;
    else body.decision = decision;
    const response = await fetch(
      `/api/meetings/${active.instanceId}/reconciliation`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      },
    );
    if (response.status === 409 && attempt === 0) {
      await loadState();
      applyConfig({ aliases: await get("/api/config/aliases") });
      continue;
    }
    const data = await response.json().catch(() => ({}));
    if (!response.ok)
      throw Error(
        data.message || t("保存名称匹配失败", "Could not save name matching"),
      );
    set(s.stateRevision, data.revision);
    set(s.stateValue, data.value);
    if (!applyConfig({ aliases: await get("/api/config/aliases") })) {
      invalidateRecord(active.instanceId);
      await refresh({ changed: [active.instanceId] });
    }
    toast.success(
      revertId
        ? t("已撤销决定", "Decision reverted")
        : t("名称匹配已保存", "Name matching saved"),
    );
    return;
  }
  throw Error(t("数据已被修改，请重试", "Data changed; please retry"));
}
export async function selectProfile(id: string) {
  set(s.stagedState, {
    selectedProfileId: id,
    lateAfterMinutesOverride: null,
    returnWindowMinutesOverride: null,
  });
  return applyOverrides();
}
export function profileGuess() {
  const profiles = (value(s.configs).profiles || []).filter(
    (profile: any) => profile.active,
  );
  const state = value(s.stateValue);
  const meeting = value(s.meeting);
  if (state.selectedProfileId) {
    const chosen = profiles.find(
      (profile: any) => profile.id === state.selectedProfileId,
    );
    if (chosen) return chosen;
  }
  return (
    profiles.find((profile: any) =>
      (profile.meetingIds || []).includes(meeting?.meetingNumber),
    ) ||
    profiles.find((profile: any) =>
      (profile.topicKeywords || []).some((keyword: string) =>
        (meeting?.topic || "").toLowerCase().includes(keyword.toLowerCase()),
      ),
    ) ||
    profiles.find((profile: any) => profile.id === "default-all") ||
    profiles[0]
  );
}
export function resetOverrides() {
  set(s.stagedState, {
    lateAfterMinutesOverride: null,
    returnWindowMinutesOverride: null,
  });
}
export async function switchMode(next: string) {
  const active = value(s.meeting);
  if (!active) return false;
  const previousMode = value(s.mode);
  if (next === "roster" && !(value(s.configs).roster || []).length) return false;
  set(s.mode, next);
  const state = { ...value(s.stateValue), mode: next };
  set(s.stateValue, state);
  try {
    const response = await fetch(`/api/meetings/${active.instanceId}/state`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ revision: value(s.stateRevision), value: state }),
    });
    if (response.status === 409) {
      await loadState();
      throw Error(t("数据已被修改，请重试", "Data changed; please retry"));
    }
    if (!response.ok) throw Error(await response.text());
    const data = await response.json();
    set(s.stateRevision, data.revision);
    invalidateRecord(active.instanceId);
    await refresh({ changed: [active.instanceId] });
    return true;
  } catch (error) {
    set(s.mode, previousMode);
    set(s.stateValue, { ...value(s.stateValue), mode: previousMode });
    throw Error(error instanceof Error ? error.message : String(error));
  }
}
export async function zoomSignIn() {
  const response = await fetch("/api/zoom/sign-in", { method: "POST" }).catch(
    () => null,
  );
  if (!response?.ok) {
    const data = await response?.json().catch(() => null);
    toast.error(data?.error === "web_sign_in_needs_port_47812"
      ? t(
          "网页登录需要端口 47812。请在桌面应用中登录、运行 attendflow-cli auth login，或配置本机回环重定向。",
          "Web sign-in needs port 47812. Sign in from the desktop app, run attendflow-cli auth login, or configure a loopback redirect.",
        )
      : t("无法开始登录", "Could not start sign-in"));
  }
}
export async function zoomSignOut() {
  if (
    !(await confirmDialog({
      title: t("退出 Zoom 登录", "Sign out of Zoom"),
      message: t(
        "要在这台电脑上退出 Zoom 登录吗？出勤助手桌面版会保留考勤记录。",
        "Sign out of Zoom on this computer? Your attendance records will stay here.",
      ),
      destructive: true,
    }))
  )
    return false;
  const response = await fetch("/api/zoom/sign-out", { method: "POST" }).catch(
    () => null,
  );
  const data = response ? await response.json().catch(() => ({})) : {};
  if (!response?.ok) {
    toast.error(t("退出失败", "Sign-out failed"));
    return false;
  }
  if (data?.revoked === true) {
    toast.success(t("已退出 Zoom 并移除授权", "Signed out and access removed"));
  } else {
    toast.show(
      t(
        "已在这台电脑上退出 Zoom。要完全移除授权，请在 Zoom 应用市场的“管理” → “已添加的应用”中移除出勤助手桌面版。",
        "Signed out on this computer. To remove access, remove AttendFlow Desktop in Zoom App Marketplace → Manage → Added Apps.",
      ),
      "success",
      15000,
      {
        href: "https://marketplace.zoom.us/user/installed",
        label: t("打开 Zoom 已添加的应用", "Open Zoom Added Apps"),
      },
    );
  }
  return true;
}
export async function zoomAction(action: string) {
  if (action === "switch_account") {
    if (await zoomSignOut()) await zoomSignIn();
  } else await zoomSignIn();
}
export function chooseLanguage(next: string) {
  localStorage.setItem("ui-language", next);
  setUiLanguage(next as any);
  toast.success(next === "zh-CN" ? t("界面语言已设置为中文。", "Interface language set to Chinese.") : t("界面语言已设置为英文。", "Interface language set to English."));
  window.location.reload();
}

export async function loadExampleDataQuiet() {
  const current = value(s.configs);
  const bundle = getExampleConfigBundle(value(s.language).startsWith("zh") ? "zh-CN" : "en");
  let nextId = Math.max(0, ...(current.roster || []).map((person: any) => Number(person.personId) || 0)) + 1;
  const idMap = new Map<string, number>();
  const roster = bundle.rosterPeople.map((person) => {
    const personId = nextId++;
    idMap.set(person.key, personId);
    return { personId, canonicalName: person.canonicalName, pinyin: person.pinyin, group: person.group, active: person.active };
  });
  const aliases = bundle.aliasMappings.map((alias) => ({ zoomName: alias.zoomName, personId: idMap.get(alias.personKey), notes: alias.notes || "" }));
  const profiles = bundle.profiles.map(({ specialParticipants, blacklist, ...profile }) => profile);
  const response = await fetch("/api/config/example-data", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ roster, aliases, profiles, rosterGroups: bundle.rosterGroups }) });
  const data = await response.json();
  if (!response.ok) throw Error(data.message || t("示例数据冲突，未添加任何数据", "Example data conflict; nothing was added"));
  await reloadGroupConfiguration();
  toast.success(t(`示例数据已写入。花名册 ${roster.length} 条，分组 ${bundle.rosterGroups.length} 个，名称匹配 ${aliases.length} 条，考勤配置 ${profiles.length} 条。`, `Example data added. Roster: ${roster.length}, groups: ${bundle.rosterGroups.length}, name matching: ${aliases.length}, attendance profiles: ${profiles.length}.`));
}
