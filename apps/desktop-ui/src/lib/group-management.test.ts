import { describe, expect, it } from "vitest";
import { groupImpact, parseGroupPatterns } from "./group-management";
import type { MeetingProfile } from "./models";

const profile = (id: string, includedSubgroups: string[], groupSortOrder: string[] = []): MeetingProfile =>
  ({ id, name: id, includedSubgroups, groupSortOrder }) as MeetingProfile;

describe("group change review", () => {
  it("counts trimmed case-sensitive members and separates exact scope, sort order and wildcard losses", () => {
    const impact = groupImpact("STAFF-1", [{ group: " STAFF-1 " }, { group: "STAFF-1", active: false }, { group: "staff-1" }], [
      profile("scope", [" STAFF-1 ", "STAFF-**", "*"], ["STAFF-1", "*1"]),
      profile("sort", ["staff-1"], [" STAFF-1 "]),
    ], "TEAM-1");
    expect(impact).toMatchObject({ total: 2, inactive: 1, affected: [
      { scope: true, sort: true, losses: [{ field: "includedSubgroups", token: "STAFF-**" }] },
      { scope: false, sort: true, losses: [] },
    ] });
  });

  it("blocks only profiles whose nonempty scope would become empty", () => {
    const impact = groupImpact("A", [], [
      profile("blocked", ["A", " A "]),
      profile("allowed", ["A", "A*"]),
      profile("sort only", [], ["A"]),
      profile("unaffected", ["a"]),
    ]);
    expect(impact.affected.map(({ profile, blocksDelete }) => [profile.id, blocksDelete])).toEqual([
      ["blocked", true], ["allowed", false], ["sort only", false],
    ]);
  });
});

describe("profile chip input", () => {
  const groups = [{ code: "legacy，code", name: "" }, { code: "TEAM", name: "" }];

  it("splits only ASCII comma and newline, preserves exact legacy tokens, and treats only * as an operator", () => {
    expect(parseGroupPatterns("TEAM,legacy，code\r\nnew\nA**?[x]{y}", groups).values)
      .toEqual(["TEAM", "legacy，code", "new", "A**?[x]{y}"]);
  });

  it("rejects other separators in new exact tokens and case-only collisions", () => {
    expect(parseGroupPatterns("good,bad；code", groups)).toEqual({ values: [], issue: "characters" });
    expect(parseGroupPatterns("team", groups)).toEqual({ values: [], issue: "conflict" });
    expect(parseGroupPatterns("Ungrouped", groups)).toEqual({ values: [], issue: "reserved" });
  });
});
