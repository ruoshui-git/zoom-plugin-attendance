import { describe, expect, it } from 'vitest';
import { getPendingMatchingIds, getRenameReviewIds, getSharedNameSplitCandidates, getSplitSuggestionsForZoomName, parseSharedNameTokens } from './name-matching';

const roster = [{ personId: 1, canonicalName: 'Ada Lovelace', pinyin: 'ada' }, { personId: 2, canonicalName: 'Grace Hopper', pinyin: 'grace' }];
describe('split suggestions', () => {
  it('matches both people from a shared name', () => expect(getSharedNameSplitCandidates('Ada Lovelace & Grace Hopper', roster).map((person) => person.personId)).toEqual([1, 2]));
  it('uses the latest historical split by name', () => expect(getSplitSuggestionsForZoomName('Shared', [{ action: 'split', zoomName: 'Shared', splitPersonIds: [1, 2], createdAt: '2026-01-01' }], roster).map((person) => person.personId)).toEqual([1, 2]));
  it('parses separators like AttendFlow', () => {
    expect(parseSharedNameTokens('张三 李四')).toEqual(['张三', '李四']);
    expect(parseSharedNameTokens('Ada | Grace')).toEqual(['Ada', 'Grace']);
    expect(parseSharedNameTokens('张三 和 李四')).toEqual(['张三', '李四']);
    expect(parseSharedNameTokens('王和平')).toEqual(['王和平']);
  });
  it('does not split a single name that contains 和', () => expect(getSharedNameSplitCandidates('王和平', [{ personId: 3, canonicalName: '王' }, { personId: 4, canonicalName: '平' }])).toEqual([]));
});

describe('rename review', () => {
  const people = [
    { personId: 1, canonicalName: '张三', pinyin: 'zhang san' },
    { personId: 2, canonicalName: '李四', pinyin: 'li si' },
    { personId: 3, canonicalName: '许根生', pinyin: 'xu gen sheng' },
  ];
  const rename = (previousScreenName: string, sessionParticipantId = 'p1', timestamp = '2026-01-01T00:00:00Z') => ({ sessionParticipantId, previousScreenName, nextScreenName: 'new name', timestamp });
  const row = (matchStatus: string, personId?: number, sessionParticipantId = 'p1') => ({ sessionParticipantId, matchStatus, personId });

  it('does not review an unmatched to matched rename and counts zero', () => {
    const changes = [rename('许根生 许')];
    const rows = [row('matched', 3)];
    expect(getRenameReviewIds(changes, rows, [], people, [])).toEqual(new Set());
    expect(getPendingMatchingIds(rows, changes, [], people, []).size).toBe(0);
  });

  it('reviews a rename from roster person A to person B', () => {
    expect(getRenameReviewIds([rename('张三')], [row('matched', 2)], [], people, [])).toEqual(new Set(['p1']));
  });

  it('reviews a rename from roster person A to unmatched and counts the participant once', () => {
    const changes = [rename('张三')];
    const rows = [row('unmatched')];
    expect(getRenameReviewIds(changes, rows, [], people, [])).toEqual(new Set(['p1']));
    expect(getPendingMatchingIds(rows, changes, [], people, [])).toEqual(new Set(['p1']));
  });

  it('uses the bare participant id for engine rows with prefixed entity ids', () => {
    // The engine gives unmatched rows `participant:<id>` and split rows `<id>:<personId>`.
    const changes = [rename('张三')];
    const rows = [{ entityId: 'participant:p1', sessionParticipantId: 'p1', matchStatus: 'unmatched' }];
    expect(getPendingMatchingIds(rows, changes, [], people, [])).toEqual(new Set(['p1']));
    const split = [{ entityId: 'p1:1', sessionParticipantId: 'p1', matchStatus: 'split', personId: 1, splitPersonIds: [1, 2] }];
    expect(getRenameReviewIds(changes, split, [], people, [])).toEqual(new Set());
    expect(getPendingMatchingIds(rows, changes, [{ sessionParticipantId: 'participant:p1', action: 'guest' }], people, [])).toEqual(new Set());
  });

  it('does not review a rename that still matches person A by pinyin', () => {
    expect(getRenameReviewIds([rename('张三')], [row('matched', 1)], [], people, [])).toEqual(new Set());
  });

  it('does not review a rename with a keep match decision', () => {
    expect(getRenameReviewIds([rename('张三')], [row('matched', 2)], [{ sessionParticipantId: 'p1', action: 'name_change_keep_match' }], people, [])).toEqual(new Set());
  });

  it('uses the first rename event previous name', () => {
    const changes = [rename('许根生 许', 'p1', '2026-01-01T00:00:00Z'), rename('张三', 'p1', '2026-01-02T00:00:00Z')];
    expect(getRenameReviewIds(changes, [row('matched', 3)], [], people, [])).toEqual(new Set());
  });
});
