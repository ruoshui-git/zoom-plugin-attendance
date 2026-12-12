import { describe, expect, it } from 'vitest';
import { groupCodeIssue, groupDisplay, groupHasLegacyCode, groupKey, groupLabel, groupNameValid, groupPatternMatches, matchesGroupSearch, UNGROUPED_KEY } from './group-label';

describe('group labels', () => {
  it('normalizes missing and engine sentinel groups to one key', () => {
    for (const group of ['', '  ', null, undefined, '__UNGROUPED__', ' __UNGROUPED__ ']) expect(groupKey(group)).toBe(UNGROUPED_KEY);
  });
  it('trims regular groups and localizes the ungrouped label', () => {
    expect(groupKey('  Class A  ')).toBe('Class A');
    expect(groupLabel('__UNGROUPED__', 'zh-CN')).toBe('未分组');
    expect(groupLabel('', 'en')).toBe('Ungrouped');
    expect(groupLabel('  Class A ', 'en')).toBe('Class A');
  });
  it('looks up names by trimmed, case-sensitive code and searches both fields', () => {
    const groups = [{ code: 'Staff', name: 'Office' }, { code: 'staff', name: 'Faculty' }];
    expect(groupDisplay(' Staff ', groups, 'en')).toEqual({ label: 'Staff', name: 'Office', title: 'Office' });
    expect(groupDisplay('STAFF', groups, 'en')).toEqual({ label: 'STAFF', name: '', title: undefined });
    expect(groupDisplay('__UNGROUPED__', groups, 'zh-Hans').title).toBeUndefined();
    expect(matchesGroupSearch('Staff', groups, 'OFFICE', 'en')).toBe(true);
    expect(matchesGroupSearch('Staff', groups, 'faculty', 'en')).toBe(false);
    expect(matchesGroupSearch('staff', groups, 'STAFF', 'en')).toBe(true);
  });
  it('validates new codes and flags each member of a legacy collision', () => {
    const groups = [{ code: 'Staff', name: '' }, { code: 'staff', name: '' }, { code: 'A', name: '' }];
    expect(groups.map((group) => groupHasLegacyCode(group, groups))).toEqual([true, true, false]);
    expect(groupCodeIssue('a', groups, 'A')).toBeUndefined();
    expect(groupCodeIssue('a', groups)).toBe('conflict');
    expect(groupCodeIssue('组'.repeat(32))).toBeUndefined();
    expect(groupCodeIssue('组'.repeat(33))).toBe('length');
    expect(groupCodeIssue('a，b')).toBe('characters');
    expect(groupCodeIssue(' UnGrouped ')).toBe('reserved');
    expect(groupNameValid(' 行政人员 ')).toBe(true);
    expect(groupNameValid('a\nb')).toBe(false);
  });
  it('matches only * as a wildcard with the Desktop runtime semantics', () => {
    expect(groupPatternMatches('Staff-**', ' Staff-1 ')).toBe(true);
    expect(groupPatternMatches('Staff-*', 'staff-1')).toBe(false);
    expect(groupPatternMatches('Dept?*[1]', 'Dept?X[1]')).toBe(true);
    expect(groupPatternMatches('Dept?*[1]', 'DeptAX[1]')).toBe(false);
    expect(groupPatternMatches('*a', 'baa')).toBe(false);
  });
});
