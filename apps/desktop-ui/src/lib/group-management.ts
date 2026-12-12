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
  const values: string[] = [];
  for (const raw of tokens) {
    const token = trimGroupCode(raw);
    if (token.includes("*")) {
      if (/[\p{Cc}\p{Zl}\p{Zp}]/u.test(raw)) return { issue: "characters" as const, values: [] };
      values.push(token);
      continue;
    }
    if (!groups.some((group) => groupIdentity(group.code) === token)) {
      const issue = groupCodeIssue(raw, groups);
      if (issue) return { issue, values: [] };
    }
    values.push(token);
  }
  return { values };
}
