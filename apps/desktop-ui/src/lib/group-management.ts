import { groupCodeIssue, groupIdentity, groupPatternMatches, trimGroupCode } from "./group-label";
import type { MeetingProfile, RosterGroup } from "./models";

export type Translate = (zh: string, en: string) => string;

export function codeIssueText(issue: ReturnType<typeof groupCodeIssue>, t: Translate) {
  switch (issue) {
    case "length": return t("分组代码必须为 1–32 个字符。", "Group code must be 1–32 characters.");
    case "characters": return t("分组代码不能包含 *、列表分隔符、换行或控制字符。", "Group code cannot contain *, list separators, line breaks or control characters.");
    case "reserved": return t("此代码保留给未分组使用。", "This code is reserved for Ungrouped.");
    case "conflict": return t("已有相同的分组代码（忽略大小写）。", "That group code is already in use (ignoring case).");
    default: return "";
  }
}

const fields = ["includedSubgroups", "groupSortOrder"] as const;
const references = (token: string, code: string) => !token.includes("*") && groupIdentity(token) === code;

export function groupUsage(roster: readonly { group?: string; active?: boolean }[], profiles: readonly MeetingProfile[]) {
  const counts = new Map<string, { total: number; inactive: number; profiles: number }>();
  const countFor = (code: string) => {
    const count = counts.get(code) ?? { total: 0, inactive: 0, profiles: 0 };
    counts.set(code, count);
    return count;
  };
  for (const person of roster) {
    const code = groupIdentity(person.group);
    if (!code) continue;
    const count = countFor(code);
    count.total++;
    if (person.active === false) count.inactive++;
  }
  for (const profile of profiles) {
    const exactCodes = new Set(fields.flatMap((field) => (profile[field] || [])
      .filter((token) => !token.includes("*")).map(groupIdentity)).filter(Boolean));
    for (const code of exactCodes) countFor(code).profiles++;
  }
  return counts;
}

export function groupImpact(code: string, roster: readonly { group?: string; active?: boolean }[], profiles: readonly MeetingProfile[], to?: string) {
  const members = roster.filter((person) => groupIdentity(person.group) === code);
  const affected = profiles.flatMap((profile) => {
    const included = profile.includedSubgroups || [];
    const scope = included.some((token) => references(token, code));
    const sort = (profile.groupSortOrder || []).some((token) => references(token, code));
    const losses = fields.flatMap((field) => [...new Set(profile[field] || [])]
      .filter((token) => token.includes("*") && groupPatternMatches(token, code)
        && (to === undefined || !groupPatternMatches(token, to)))
      .map((token) => ({ field, token })));
    const blocksDelete = scope && included.every((token) => references(token, code));
    return scope || sort || losses.length ? [{ profile, scope, sort, losses, blocksDelete }] : [];
  });
  return { total: members.length, inactive: members.filter((person) => person.active === false).length, affected };
}

export function parseGroupPatterns(input: string, groups: readonly RosterGroup[]): { values: string[]; issue?: ReturnType<typeof groupCodeIssue> } {
  const tokens = input.split(/,|\r?\n/u).filter((token) => trimGroupCode(token));
  const codes = [...groups];
  const values: string[] = [];
  for (const raw of tokens) {
    const token = trimGroupCode(raw);
    if (token.includes("*")) {
      if (/[\p{Cc}\p{Zl}\p{Zp}]/u.test(raw)) return { issue: "characters" as const, values: [] };
      values.push(token);
      continue;
    }
    if (!codes.some((group) => groupIdentity(group.code) === token)) {
      const issue = groupCodeIssue(raw, codes);
      if (issue) return { issue, values: [] };
      codes.push({ code: token, name: "" });
    }
    values.push(token);
  }
  return { values };
}

export function groupOptionsWithCodes(groups: readonly RosterGroup[], codes: readonly unknown[]): RosterGroup[] {
  const options = new Map(groups.map((group) => [groupIdentity(group.code), group]));
  for (const value of codes) {
    const code = groupIdentity(value);
    if (code && !options.has(code)) options.set(code, { code, name: "" });
  }
  return [...options.values()];
}

// Occurrence subtraction preserves original strings, multiplicity and order.
export function subtractPatterns(tokens: readonly string[], removed: readonly string[]): string[] {
  const remaining = new Map<string, number>();
  for (const token of removed) remaining.set(token, (remaining.get(token) ?? 0) + 1);
  return tokens.filter((token) => {
    const count = remaining.get(token) ?? 0;
    if (!count) return true;
    remaining.set(token, count - 1);
    return false;
  });
}

export function rebasePatterns(original: string[], draft: string[], current: string[]): string[] {
  const sameOrder = (a: string[], b: string[]) => a.length === b.length && a.every((token, i) => token === b[i]);
  if (sameOrder(draft, original)) return current;
  if (sameOrder(current, original)) return draft;

  const added = subtractPatterns(draft, original);
  const removed = subtractPatterns(original, draft);
  const concurrentAdded = subtractPatterns(current, original);
  const concurrentRemoved = subtractPatterns(original, current);
  if (sameOrder(draft, [...subtractPatterns(original, removed), ...added])) {
    return [...subtractPatterns(current, subtractPatterns(removed, concurrentRemoved)), ...subtractPatterns(added, concurrentAdded)];
  }
  return [...subtractPatterns(draft, subtractPatterns(concurrentRemoved, removed)), ...subtractPatterns(concurrentAdded, added)];
}
