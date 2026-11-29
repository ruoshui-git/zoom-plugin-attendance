import { describe, expect, it } from 'vitest';
import { eventMatchesSearch } from './event-search';

describe('eventMatchesSearch', () => {
  it('matches an event through pinyin stored on its participant row', () => {
    const event = { participant: { participantUUID: 'p1', screenName: '张伟' } };
    const rows = [{ participantUUID: 'p1', canonicalName: '张伟', pinyin: 'zhangwei' }];
    expect(eventMatchesSearch(event, rows, 'zhangwei')).toBe(true);
    expect(eventMatchesSearch(event, rows, 'wangwu')).toBe(false);
  });

  it('searches either old or new name in a name-change event', () => {
    const event = { previousScreenName: 'Old Name', nextScreenName: 'New Name' };
    expect(eventMatchesSearch(event, [], 'old name')).toBe(true);
    expect(eventMatchesSearch(event, [], 'new name')).toBe(true);
  });

  it('transliterates historical event names directly, even without attendance rows', () => {
    const event = { previousScreenName: '张伟', nextScreenName: '李明' };
    expect(eventMatchesSearch(event, [], 'Zhang Wei')).toBe(true);
    expect(eventMatchesSearch(event, [], 'liming')).toBe(true);
    expect(eventMatchesSearch({ screenName: '张伟' }, [], 'zhang')).toBe(true);
    expect(eventMatchesSearch({ participant: { screenName: '李明' } }, [], 'liming')).toBe(true);
  });

  it('honors event spellings and prioritizes participant IDs over shared display names', () => {
    const event = { participant: { participantUUID: 'earlier-id', screenName: '张伟', screenNamePinyin: 'changwei' } };
    const rows = [
      { participantUUID: 'other-id', zoomName: '张伟', pinyin: 'otherperson' },
      { participantUUID: 'latest-id', participantUUIDs: ['earlier-id', 'latest-id'], zoomName: '张伟', pinyin: 'willchang' },
    ];
    expect(eventMatchesSearch(event, [], 'chang wei')).toBe(true);
    expect(eventMatchesSearch(event, rows, 'will chang')).toBe(true);
    expect(eventMatchesSearch(event, rows, 'otherperson')).toBe(false);
  });
});
