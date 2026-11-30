export const DEFAULT_FILTER_SECTION_ORDER = ['expectation', 'group'];
export const STATUS_ORDER = ['present', 'late', 'returnedAfterLongAbsence', 'leftEarly', 'missing'];
import { groupKey } from './group-label';
import { buildPinyin, matchesNameSearch, normalizeSearchName } from './name-search';

export function cameraKey(row: any, basis: 'now' | 'ever' = 'ever'): 'on' | 'off' | 'unknown' {
  if (basis === 'now') return !row?.isCurrentlyPresent || typeof row?.media?.videoOn !== 'boolean' ? 'unknown' : row.media.videoOn ? 'on' : 'off';
  const value = row?.cameraOnMinutes;
  return value == null || !Number.isFinite(value) ? 'unknown' : value > 0 ? 'on' : 'off';
}

export function sortGroupsByProfilePatterns(groups: string[], patterns: string[] = []) {
  const matches = (pattern: string, group: string) => {
    const segments = pattern.trim().split('*'); const startsWildcard = pattern.trim().startsWith('*'); const endsWildcard = pattern.trim().endsWith('*');
    let cursor = 0;
    for (let i = 0; i < segments.length; i++) {
      const segment = segments[i]; if (!segment) continue;
      if (i === 0 && !startsWildcard) { if (!group.startsWith(segment)) return false; cursor = segment.length; continue; }
      const found = group.indexOf(segment, cursor); if (found < 0) return false; cursor = found + segment.length;
      if (i === segments.length - 1 && !endsWildcard) return cursor === group.length;
    }
    return endsWildcard || cursor === group.length;
  };
  const rank = (group: string) => patterns.findIndex((pattern) => matches(pattern, group));
  return [...groups].sort((a, b) => {
    const ar = rank(a), br = rank(b);
    if (ar >= 0 && br >= 0 && ar !== br) return ar - br;
    if (ar >= 0 && br < 0) return -1;
    if (ar < 0 && br >= 0) return 1;
    return a.localeCompare(b, 'zh-CN');
  });
}

export function reorderItems<T>(items: T[], from: number, to: number) {
  if (from < 0 || to < 0 || from >= items.length || to >= items.length || from === to) return [...items];
  const next = [...items]; const [item] = next.splice(from, 1); next.splice(to, 0, item); return next;
}

/** Merge a reordered visible subset back into its original slots. */
export function mergeVisibleOrder<T>(all: T[], visible: T[], reorderedVisible: T[]) {
  const visibleSet = new Set(visible);
  let index = 0;
  return all.map((item) => visibleSet.has(item) ? reorderedVisible[index++] : item);
}

const filterOrderKeys = { section: 'sections', group: 'groups', expectation: 'expectations', camera: 'cameras' } as const;

export function filterDragList(type: unknown) {
  switch (type) {
    case 'filter-section': return 'section';
    case 'filter-group': return 'group';
    case 'filter-expectation': return 'expectation';
    case 'filter-camera': return 'camera';
  }
}

export function filterSortableId(list: string, value: string) {
  return `${list}:${value}`;
}

/** Pure order update used by the filter panel's dnd-kit onDragEnd handler. */
export function applyFilterDragEnd(orders: { sections: string[]; groups: string[]; expectations: string[]; cameras?: string[] }, event: any, useMove: (items: { id: string; value: string }[], event: any) => { id: string; value: string }[], visibleSections = orders.sections) {
  if (event?.canceled || event?.operation?.canceled) return orders;
  const source = event?.operation?.source ?? event?.source;
  const list = filterDragList(source?.type);
  if (!list) return orders;
  const key = filterOrderKeys[list];
  const current = key === 'sections' ? visibleSections : (orders[key] ?? []);
  const items = current.map((value) => ({ id: filterSortableId(list, value), value }));
  const moved = useMove(items, event).map((item) => item.value);
  return { ...orders, [key]: key === 'sections' ? mergeVisibleOrder(orders.sections, visibleSections, moved) : moved };
}

export function createFilterDropScheduler() {
  let pending: (() => void) | undefined;

  function cancel() {
    pending = undefined;
  }

  function schedule(commit: () => void) {
    pending = commit;
  }

  function flush(isIdle: boolean) {
    if (!isIdle) return;
    const commit = pending;
    pending = undefined;
    commit?.();
  }

  return { cancel, schedule, flush };
}

/** Apply a dnd-kit sortable event to a filter order, preserving hidden section slots. */
export function reorderFilterOrder<T extends { id: string }>(order: string[], visibleOrder: string[], event: any, useMove: (items: T[], event: any) => T[]) {
  const visible = visibleOrder.map((id) => ({ id })) as T[];
  const reordered = useMove(visible, event).map((item) => item.id);
  return mergeVisibleOrder(order, visibleOrder, reordered);
}

export type AttendanceSortKey = 'name' | 'firstJoin' | 'lastSeen' | 'minutes';
export type AttendanceSort = { key: AttendanceSortKey; ascending: boolean };

function attendanceSortValue(row: any, key: Exclude<AttendanceSortKey, 'name'>): number {
  if (key === 'minutes') return row.totalPresenceMinutes == null ? NaN : Number(row.totalPresenceMinutes);
  return Date.parse((key === 'firstJoin' ? row.firstJoinAt : row.lastSeenAt) || '');
}

export function sortAttendanceRows(rows: any[], options: { sectionOrder?: string[]; disabledSections?: string[]; groups?: string[]; expectations?: string[]; cameras?: string[]; selectedGroups?: string[]; selectedExpectations?: string[]; selectedCameras?: string[]; cameraBasis?: 'now' | 'ever'; generatePinyin?: boolean; ascending?: boolean; sort?: AttendanceSort } = {}) {
  const { sectionOrder = DEFAULT_FILTER_SECTION_ORDER, disabledSections = [], groups = [], expectations = ['expected', 'unexpected'], cameras = ['on', 'off', 'unknown'], selectedGroups = [], selectedExpectations = ['expected', 'unexpected'], selectedCameras = ['on', 'off', 'unknown'], cameraBasis = 'ever', generatePinyin = false, ascending = true, sort = { key: 'name', ascending } } = options;
  const activeSections = sectionOrder.filter((section) => !disabledSections.includes(section));
  const direction = sort.ascending ? 1 : -1;
  const nameKeys = new Map<any, string>(rows.map((row) => {
    const name = row.canonicalName || row.zoomName || '';
    return [row, row.pinyin || (generatePinyin ? buildPinyin(name) : name)];
  }));
  const sortKey = sort.key;
  const columnValues = sortKey === 'name' ? null : new Map(rows.map((row) => [row, attendanceSortValue(row, sortKey)]));
  const compareNames = (a: any, b: any) => (nameKeys.get(a) ?? '').localeCompare(nameKeys.get(b) ?? '', 'zh-CN');
  return [...rows].sort((a, b) => {
    for (const section of activeSections) {
      const aKey = section === 'camera' ? cameraKey(a, cameraBasis) : section === 'group' ? groupKey(a.group) : (a.isExpected === false ? 'unexpected' : 'expected');
      const bKey = section === 'camera' ? cameraKey(b, cameraBasis) : section === 'group' ? groupKey(b.group) : (b.isExpected === false ? 'unexpected' : 'expected');
      const order = section === 'camera' ? cameras : section === 'group' ? groups : expectations;
      const selected = section === 'camera' ? selectedCameras : section === 'group' ? selectedGroups : selectedExpectations;
      const diff = Number(selected.includes(bKey)) - Number(selected.includes(aKey)) || order.indexOf(aKey) - order.indexOf(bKey);
      if (diff) return diff;
    }
    if (columnValues) {
      const aValue = columnValues.get(a) ?? NaN, bValue = columnValues.get(b) ?? NaN;
      const aKnown = Number.isFinite(aValue), bKnown = Number.isFinite(bValue);
      if (aKnown !== bKnown) return aKnown ? -1 : 1;
      if (aKnown && aValue !== bValue) return (aValue - bValue) * direction;
      return compareNames(a, b);
    }
    const statusDiff = STATUS_ORDER.indexOf(a.currentStatus) - STATUS_ORDER.indexOf(b.currentStatus);
    if (statusDiff) return (STATUS_ORDER.indexOf(a.currentStatus) < 0 ? 999 : STATUS_ORDER.indexOf(a.currentStatus)) - (STATUS_ORDER.indexOf(b.currentStatus) < 0 ? 999 : STATUS_ORDER.indexOf(b.currentStatus));
    return compareNames(a, b) * direction;
  });
}

export function filterAttendanceRows(rows: any[], options: { status?: string; groups?: string[]; expectations?: string[]; search?: string; roster?: boolean } = {}) {
  return rows.filter((row) => {
    if (options.status && options.status !== 'total' && !(row.tags || []).includes(options.status)) return false;
    if (options.roster && options.groups && !options.groups.includes(groupKey(row.group))) return false;
    if (options.roster && options.expectations && !options.expectations.includes(row.isExpected === false ? 'unexpected' : 'expected')) return false;
    return rowMatchesSearch(row, options.search || '');
  });
}

/** Search the canonical name and current and former Zoom names. */
export function rowMatchesSearch(row: any, query: string) {
  return matchesNameSearch(normalizeSearchName(query),
    [row.canonicalName, row.zoomName, ...(Array.isArray(row.zoomNames) ? row.zoomNames : [])],
    [row.pinyin, row.zoomPinyin, row.canonicalPinyin]);
}
