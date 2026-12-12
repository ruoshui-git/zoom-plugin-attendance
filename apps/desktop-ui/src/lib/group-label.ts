import type { RosterGroup } from './models';

export const UNGROUPED_KEY = '未分组';

// Match Rust str::trim and its Unicode White_Space property.
export function trimGroupCode(code: string): string {
  return code.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
}

export function groupIdentity(group: unknown): string {
  const code = group == null ? '' : trimGroupCode(String(group));
  return code === '__UNGROUPED__' ? '' : code;
}

export function groupKey(group: unknown): string {
  return groupIdentity(group) || UNGROUPED_KEY;
}

export function groupLabel(group: unknown, language: string): string {
  const key = groupKey(group);
  return key === UNGROUPED_KEY ? (language.startsWith('zh') ? '未分组' : 'Ungrouped') : key;
}

export function groupDisplay(group: unknown, groups: readonly RosterGroup[], language: string) {
  const code = groupIdentity(group);
  const label = code || groupLabel('', language);
  const name = code ? groups.find((entry) => groupIdentity(entry.code) === code)?.name || '' : '';
  return { label, name, title: name || undefined };
}

export function matchesGroupSearch(group: unknown, groups: readonly RosterGroup[], query: string, language: string): boolean {
  const term = trimGroupCode(query).toLowerCase();
  const { label, name } = groupDisplay(group, groups, language);
  return label.toLowerCase().includes(term) || name.toLowerCase().includes(term);
}

const controlOrLineBreak = /[\p{Cc}\p{Zl}\p{Zp}]/u;

export function groupCodeIssue(input: string, groups: readonly RosterGroup[] = [], currentCode?: string) {
  const code = trimGroupCode(input);
  const length = Array.from(code).length;
  if (!length || length > 32) return 'length';
  if (controlOrLineBreak.test(input) || /[*,，、;；]/u.test(code)) return 'characters';
  const lower = code.toLowerCase();
  if (['__ungrouped__', '未分组', 'ungrouped'].includes(lower)) return 'reserved';
  if (groups.some((group) => {
    const existing = trimGroupCode(group.code);
    return existing !== currentCode && existing.toLowerCase() === lower;
  })) return 'conflict';
}

export function groupNameValid(name: string): boolean {
  return !controlOrLineBreak.test(name) && Array.from(trimGroupCode(name)).length <= 80;
}

export function groupHasLegacyCode(group: RosterGroup, groups: readonly RosterGroup[]): boolean {
  return Boolean(groupCodeIssue(group.code, groups, trimGroupCode(group.code)));
}

export function compareGroupCodes(a: string, b: string): number {
  return a.localeCompare(b, 'zh-CN', { numeric: true });
}

/** Mirrors the Desktop runtime matcher in attend-engine/src/names.rs. */
export function groupPatternMatches(input: string, group: string): boolean {
  const pattern = trimGroupCode(input);
  const value = trimGroupCode(group);
  if (!pattern) return false;
  const segments = pattern.split('*').filter(Boolean);
  let cursor = 0;
  for (const [index, segment] of segments.entries()) {
    if (index === 0 && !pattern.startsWith('*')) {
      if (!value.startsWith(segment)) return false;
      cursor = segment.length;
    } else {
      const found = value.indexOf(segment, cursor);
      if (found < 0) return false;
      cursor = found + segment.length;
    }
  }
  return pattern.endsWith('*') || cursor === value.length;
}
