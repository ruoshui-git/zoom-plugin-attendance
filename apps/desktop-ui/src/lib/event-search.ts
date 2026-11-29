import { rowMatchesSearch } from './attendance-filters';
import { matchesNameSearch, normalizeSearchName } from './name-search';

/** Search an event's visible names and its matched attendance row, including stored pinyin. */
export function eventMatchesSearch(event: any, rows: any[], query: string) {
  const needle = normalizeSearchName(query || '');
  if (!needle) return true;
  const names = [
    event?.screenName,
    event?.participant?.screenName,
    event?.previousScreenName,
    event?.previous_screen_name,
    event?.nextScreenName,
    event?.next_screen_name,
  ];
  if (matchesNameSearch(needle, names, [event?.screenNamePinyin, event?.participant?.screenNamePinyin])) return true;

  const participant = event?.participant || event;
  const ids = new Set([participant?.participantUUID, participant?.sessionParticipantId, participant?.entityId,
    event?.participantUUID, event?.sessionParticipantId].filter((id) => id != null).map(String));
  const linkedRows = ids.size ? rows.filter((row) => {
    const historicalIds = Array.isArray(row.participantUUIDs) ? row.participantUUIDs : [];
    const rowIds = [row.sessionParticipantId, row.participantUUID, row.entityId, ...historicalIds];
    return rowIds.some((id) => id != null && ids.has(String(id)));
  }) : [];
  if (linkedRows.length) return linkedRows.some((row) => rowMatchesSearch(row, needle));

  const screenName = participant?.screenName || event?.screenName;
  return Boolean(screenName) && rows.some((row) => {
    const historicalNames = Array.isArray(row.zoomNames) ? row.zoomNames : [];
    return [row.zoomName, row.canonicalName, row.screenName, ...historicalNames].includes(screenName)
      && rowMatchesSearch(row, needle);
  });
}
