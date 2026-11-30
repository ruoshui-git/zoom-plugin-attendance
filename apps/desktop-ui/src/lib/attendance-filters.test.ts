import { describe, expect, it, vi } from 'vitest';
import { move } from '@dnd-kit/helpers';
import { applyFilterDragEnd, cameraKey, createFilterDropScheduler, filterAttendanceRows, reorderItems, sortAttendanceRows, sortGroupsByProfilePatterns, rowMatchesSearch } from './attendance-filters';

const rows = [
  { canonicalName: '乙', pinyin: 'yi', currentStatus: 'present', group: 'B', isExpected: true, tags: ['seen'] },
  { canonicalName: '甲', pinyin: 'jia', currentStatus: 'present', group: 'A', isExpected: false, tags: ['seen'] },
  { canonicalName: '丁', pinyin: 'ding', currentStatus: 'late', group: 'A', isExpected: true, tags: ['late'] },
];

describe('attendance filters', () => {
  it('sorts minutes descending within groups and breaks ties by name A→Z', () => {
    const ada = { canonicalName: 'Ada', group: 'A', totalPresenceMinutes: 30, currentStatus: 'late' };
    const zoe = { canonicalName: 'Zoe', group: 'A', totalPresenceMinutes: 30, currentStatus: 'present' };
    const bee = { canonicalName: 'Bee', group: 'A', totalPresenceMinutes: 10, currentStatus: 'present' };
    const max = { canonicalName: 'Max', group: 'B', totalPresenceMinutes: 50, currentStatus: 'present' };
    const input = [zoe, max, bee, ada];
    const groupedSort = { sectionOrder: ['group'], groups: ['A', 'B'], sort: { key: 'minutes' as const, ascending: false } };
    expect(sortAttendanceRows(input, groupedSort)).toEqual([ada, zoe, bee, max]);
    expect(sortAttendanceRows(input, { ...groupedSort, disabledSections: ['group'] })).toEqual([max, ada, zoe, bee]);
  });

  it('puts missing minutes last in both directions and keeps zero as a value', () => {
    const zero = { canonicalName: 'Zoe', totalPresenceMinutes: 0 };
    const five = { canonicalName: 'Bea', totalPresenceMinutes: 5 };
    const missing = { canonicalName: 'Ada' };
    const input = [five, missing, zero];
    expect(sortAttendanceRows(input, { sectionOrder: [], sort: { key: 'minutes', ascending: true } })).toEqual([zero, five, missing]);
    expect(sortAttendanceRows(input, { sectionOrder: [], sort: { key: 'minutes', ascending: false } })).toEqual([five, zero, missing]);
  });

  it.each(['firstJoin', 'lastSeen'] as const)('puts missing %s timestamps last in both directions', (key) => {
    const early = { firstJoinAt: '2026-01-01T10:00:00Z', lastSeenAt: '2026-01-01T12:00:00Z' };
    const late = { firstJoinAt: '2026-01-01T10:30:00Z', lastSeenAt: '2026-01-01T12:30:00Z' };
    const missing = { canonicalName: 'Ada' };
    const input = [late, missing, early];
    expect(sortAttendanceRows(input, { sectionOrder: [], sort: { key, ascending: true } })).toEqual([early, late, missing]);
    expect(sortAttendanceRows(input, { sectionOrder: [], sort: { key, ascending: false } })).toEqual([late, early, missing]);
  });

  it('keeps status priority and pinyin direction for the explicit name key', () => {
    const options = { sectionOrder: [], ascending: false };
    expect(sortAttendanceRows(rows, { ...options, sort: { key: 'name', ascending: false } })).toEqual([rows[0], rows[1], rows[2]]);
    expect(sortAttendanceRows(rows, options)).toEqual([rows[0], rows[1], rows[2]]);
  });

  it('classifies camera state for current and historical bases', () => {
    expect(cameraKey({isCurrentlyPresent:true,media:{videoOn:true}},'now')).toBe('on');
    expect(cameraKey({isCurrentlyPresent:true,media:{videoOn:false}},'now')).toBe('off');
    expect(cameraKey({isCurrentlyPresent:false,media:{videoOn:true}},'now')).toBe('unknown');
    expect(cameraKey({isCurrentlyPresent:true,media:{}},'now')).toBe('unknown');
    expect(cameraKey({cameraOnMinutes:2},'ever')).toBe('on');
    expect(cameraKey({cameraOnMinutes:0},'ever')).toBe('off');
    expect(cameraKey({cameraOnMinutes:null},'ever')).toBe('unknown');
    expect(cameraKey({},'ever')).toBe('unknown');
    expect(cameraKey({cameraOnMinutes:Infinity},'ever')).toBe('unknown');
  });
  it('sorts by camera chip order and respects camera section priority', () => {
    const cameraRows = [
      { canonicalName: 'On', cameraOnMinutes: 1, group: 'A' },
      { canonicalName: 'Off', cameraOnMinutes: 0, group: 'B' },
    ];
    expect(sortAttendanceRows(cameraRows, { sectionOrder: ['camera'], cameras: ['off','on','unknown'] }).map((r) => r.canonicalName)).toEqual(['Off','On']);
    const rowsWithConflict = [
      { canonicalName: 'OnA', cameraOnMinutes: 1, group: 'A' },
      { canonicalName: 'OffB', cameraOnMinutes: 0, group: 'B' },
    ];
    expect(sortAttendanceRows(rowsWithConflict, { sectionOrder: ['camera','group'], cameras: ['off','on','unknown'], groups: ['A','B'] })[0].canonicalName).toBe('OffB');
    expect(sortAttendanceRows(rowsWithConflict, { sectionOrder: ['group','camera'], cameras: ['off','on','unknown'], groups: ['A','B'] })[0].canonicalName).toBe('OnA');
  });
  const filterOrders = {
    sections: ['expectation', 'group', 'camera'],
    groups: ['on', 'off', 'camera:unknown'],
    expectations: ['expected', 'unexpected'],
    cameras: ['on', 'off', 'unknown'],
  };

  it.each([
    { list: 'group', from: 'on', to: 'camera:unknown', key: 'groups', order: ['off', 'camera:unknown', 'on'] },
    { list: 'camera', from: 'on', to: 'unknown', key: 'cameras', order: ['off', 'unknown', 'on'] },
    { list: 'expectation', from: 'expected', to: 'unexpected', key: 'expectations', order: ['unexpected', 'expected'] },
    { list: 'section', from: 'group', to: 'camera', key: 'sections', order: ['expectation', 'camera', 'group'] },
  ])('reorders only the $list list with namespaced IDs and returns raw values', ({ list, from, to, key, order }) => {
    const result = applyFilterDragEnd(filterOrders, {
      operation: { source: { id: `${list}:${from}`, type: `filter-${list}` }, target: { id: `${list}:${to}` } },
    }, move);
    expect(result).toEqual({ ...filterOrders, [key]: order });
  });

  it('leaves every filter order unchanged when a drag is canceled', () => {
    const moveItems = vi.fn(() => []);
    const result = applyFilterDragEnd(filterOrders, {
      canceled: true,
      operation: { source: { id: 'group:on', type: 'filter-group' }, target: { id: 'group:off' } },
    }, moveItems);
    expect(result).toEqual(filterOrders);
    expect(moveItems).not.toHaveBeenCalled();
  });
  it('section order moves group priority ahead of roster scope', () => {
    const expectedFirst = sortAttendanceRows(rows, { sectionOrder: ['expectation', 'group'], groups: ['A','B'], selectedGroups: ['A','B'] });
    const groupFirst = sortAttendanceRows(rows, { sectionOrder: ['group', 'expectation'], groups: ['B','A'], selectedGroups: ['A','B'] });
    expect(expectedFirst[0].canonicalName).toBe('丁');
    expect(groupFirst[0].canonicalName).toBe('乙');
    expect(groupFirst.map((r) => r.canonicalName)).not.toEqual(expectedFirst.map((r) => r.canonicalName));
  });
  it('chip order changes group row order and deselection hides rows', () => {
    expect(sortAttendanceRows(rows, { sectionOrder:['group'], groups:['A','B'], selectedGroups:['A','B'] })[0].group).toBe('A');
    expect(sortAttendanceRows(rows, { sectionOrder:['group'], groups:['B','A'], selectedGroups:['A','B'] })[0].group).toBe('B');
    expect(filterAttendanceRows(rows, { roster:true, groups:['A'] })).toHaveLength(2);
  });
  it('matches engine and empty ungrouped values to the single ungrouped chip', () => {
    const ungrouped = [{ group: '__UNGROUPED__' }, { group: '' }];
    expect(filterAttendanceRows(ungrouped, { roster: true, groups: ['未分组'] })).toEqual(ungrouped);
    expect(filterAttendanceRows(ungrouped, { roster: true, groups: ['未分组', 'A', 'B'] })).toEqual(ungrouped);
  });
  it('status preset filters to one status and base order is status then pinyin', () => {
    expect(filterAttendanceRows(rows, { status:'late' }).map((r) => r.canonicalName)).toEqual(['丁']);
    expect(sortAttendanceRows(rows, { sectionOrder:[] }).map((r) => r.canonicalName)).toEqual(['甲','乙','丁']);
  });
  it('searches current and historical names independently with normalized text', () => {
    const searchRows = [
      { canonicalName: 'Ada Lovelace', zoomName: '新名字', zoomNames: ['旧名字', '新名字'] },
      { canonicalName: "O'Neil", zoomName: 'Other' },
      { canonicalName: 'Alpha', zoomName: 'Beta' },
    ];
    expect(filterAttendanceRows(searchRows, { search: '旧名' })).toEqual([searchRows[0]]);
    expect(filterAttendanceRows(searchRows, { search: 'ada lovelace' })).toEqual([searchRows[0]]);
    expect(filterAttendanceRows(searchRows, { search: 'adalovelace' })).toEqual([searchRows[0]]);
    expect(filterAttendanceRows(searchRows, { search: 'oneil' })).toEqual([searchRows[1]]);
    expect(filterAttendanceRows(searchRows, { search: 'AlphaBeta' })).toEqual([]);
    expect(filterAttendanceRows(searchRows, { search: '' })).toEqual(searchRows);
    expect(filterAttendanceRows(searchRows, { search: '　   ' })).toEqual(searchRows);
  });
  it('seeds chip order from profile patterns', () => {
    expect(sortGroupsByProfilePatterns(['Blue','Red','Green'], ['Red','Blue'])).toEqual(['Red','Blue','Green']);
  });
  it('reorders items by pointer drag target index', () => {
    expect(reorderItems(['expectation','group'], 1, 0)).toEqual(['group','expectation']);
  });
  it('keeps a hidden expectation section in its slot when visible sections reorder', () => {
    const result = applyFilterDragEnd({ sections: ['expectation','group','other'], groups: ['A','B'], expectations: ['expected','unexpected'] }, { source: { type: 'filter-section' } }, (items) => [...items].reverse(), ['group','other']);
    expect(result.sections).toEqual(['expectation','other','group']);
  });
});

describe('filter drop scheduling', () => {
  it('runs only the latest drop redraw', () => {
    const scheduler = createFilterDropScheduler();
    const first = vi.fn();
    const latest = vi.fn();
    scheduler.schedule(first);
    scheduler.flush(false);
    scheduler.schedule(latest);
    scheduler.flush(true);
    scheduler.flush(true);
    expect(first).not.toHaveBeenCalled();
    expect(latest).toHaveBeenCalledTimes(1);
  });

  it('cancels a pending redraw on the next drag start or teardown', () => {
    const scheduler = createFilterDropScheduler();
    const commit = vi.fn();
    scheduler.schedule(commit);
    scheduler.flush(false);
    scheduler.cancel();
    scheduler.flush(true);
    expect(commit).not.toHaveBeenCalled();
  });

  it('waits for idle and redraws once', () => {
    const scheduler = createFilterDropScheduler();
    const commit = vi.fn();
    scheduler.schedule(commit);
    scheduler.flush(false);
    scheduler.flush(false);
    expect(commit).not.toHaveBeenCalled();
    scheduler.flush(true);
    scheduler.flush(true);
    expect(commit).toHaveBeenCalledTimes(1);
  });
});

describe('rowMatchesSearch', () => {
  it('matches earlier Zoom names and ignores spacing/punctuation', () => {
    const row = { canonicalName: '王伟', zoomName: '新名字', zoomNames: ['旧名字', '新名字'], pinyin: 'wangwei' };
    expect(rowMatchesSearch(row, '旧名')).toBe(true);
    expect(rowMatchesSearch(row, 'Wang Wei')).toBe(true);
    expect(rowMatchesSearch(row, '  ')).toBe(true);
    expect(rowMatchesSearch(row, '别人')).toBe(false);
  });

  it('generates pinyin for generic, unmatched, and roster display names', () => {
    expect(rowMatchesSearch({ zoomName: '张伟' }, 'Zhang Wei')).toBe(true);
    expect(rowMatchesSearch({ zoomName: '李明', zoomNames: ['张伟', '李明'], matchStatus: 'unmatched', pinyin: null }, 'zhangwei')).toBe(true);
    const matched = { canonicalName: '张伟', zoomName: '李明', pinyin: 'willchang' };
    expect(rowMatchesSearch(matched, 'li ming')).toBe(true);
    expect(rowMatchesSearch(matched, 'zhangwei')).toBe(true);
    expect(rowMatchesSearch(matched, 'Will Chang')).toBe(true);
  });

  it('sorts live names by generated pinyin with a preference for saved spellings', () => {
    const names = [{ zoomName: '张伟' }, { zoomName: 'Alice' }, { zoomName: '李明' }, { canonicalName: '陈敏', pinyin: 'minchen' }];
    const options = { sectionOrder: [], generatePinyin: true };
    expect(sortAttendanceRows(names, options)).toEqual([names[1], names[2], names[3], names[0]]);
    expect(sortAttendanceRows(names, { ...options, ascending: false })).toEqual([names[0], names[3], names[2], names[1]]);
  });
});
