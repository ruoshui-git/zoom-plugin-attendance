import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import NameMatchingPanel from './NameMatchingPanel.svelte';

const roster = [
  { personId: 10, canonicalName: 'Ada Lovelace', pinyin: 'ada lovelace', active: true },
  { personId: 11, canonicalName: 'Grace Hopper', pinyin: 'grace hopper', active: true },
];

describe('NameMatchingPanel action visibility', () => {
  afterEach(() => cleanup());
  it('shows candidate matches and More for unmatched rows, with manual controls collapsed', () => {
    render(NameMatchingPanel, { rows: [{ entityId: 'p1', sessionParticipantId: 'p1', zoomName: 'Ada Lovelace', matchStatus: 'unmatched' }], roster, decisions: [] });
    expect(screen.getByRole('button', { name: 'Match Ada Lovelace' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'More ▾' })).toBeTruthy();
    expect(screen.queryByRole('combobox', { name: 'Select person' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Mark Guest' })).toBeNull();
  });

  it('shows Mark Guest only when there are no candidates and Split Shared only for confirmed shared-name candidates', () => {
    render(NameMatchingPanel, { rows: [
      { entityId: 'guest', zoomName: 'Unknown', matchStatus: 'unmatched' },
      { entityId: 'shared', zoomName: 'Ada Lovelace & Grace Hopper', matchStatus: 'unmatched', sharedName: true },
    ], roster, decisions: [] });
    const cards = screen.getAllByRole('article');
    expect(within(cards[0]).getByRole('button', { name: 'Mark Guest' })).toBeTruthy();
    expect(within(cards[0]).queryByRole('button', { name: /Split Shared/ })).toBeNull();
    expect(within(cards[1]).getByRole('button', { name: 'Split Shared (2)' })).toBeTruthy();
  });

  it('renders resolved decisions and hides Revert in read-only mode', () => {
    render(NameMatchingPanel, { rows: [], roster, decisions: [{ id: 'd1', zoomName: 'Ada', action: 'match', canonicalName: 'Ada Lovelace' }], readOnly: true });
    expect(screen.getByText('Matched')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Revert' })).toBeNull();
  });

  it('expands searchable manual match only after More is opened', async () => {
    render(NameMatchingPanel, { rows: [{ entityId: 'p1', sessionParticipantId: 'p1', zoomName: 'Unknown', matchStatus: 'unmatched' }], roster, decisions: [] });
    expect(screen.queryByRole('combobox', { name: 'Search roster' })).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'More ▾' }));
    expect(screen.getByRole('combobox', { name: 'Search roster' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Confirm Match' }).hasAttribute('disabled')).toBe(true);
  });

  it('gates Keep Match on a known previous alias for name changes', () => {
    render(NameMatchingPanel, { rows: [], roster, decisions: [], nameChanges: [
      { id: 'n1', sessionParticipantId: 'p1', previousScreenName: 'Known Nick', nextScreenName: 'Renamed' },
      { id: 'n2', sessionParticipantId: 'p2', previousScreenName: 'Unknown', nextScreenName: 'Other Name' },
    ], aliases: [{ zoomName: 'Known Nick', personId: 10 }] });
    expect(screen.getAllByRole('button', { name: 'Keep Match' })).toHaveLength(1);
  });

  it('keeps the previous alias match when a participant is renamed', async () => {
    const onDecision = vi.fn(async () => {});
    render(NameMatchingPanel, {
      rows: [{ entityId: 'participant:p1', sessionParticipantId: 'p1', zoomName: 'Renamed', matchStatus: 'unmatched' }],
      roster,
      decisions: [],
      nameChanges: [{ id: 'n1', sessionParticipantId: 'p1', previousScreenName: 'Known Nick', nextScreenName: 'Renamed' }],
      aliases: [{ zoomName: 'Known Nick', personId: 10 }],
      onDecision,
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Keep Match' }));
    expect(onDecision).toHaveBeenCalledWith(expect.objectContaining({
      action: 'name_change_keep_match', sessionParticipantId: 'p1', personId: 10, zoomNameAtDecision: 'Renamed',
    }));
  });

  it('reverts a legacy decision by its decision ID', async () => {
    const onRevert = vi.fn(async () => {});
    render(NameMatchingPanel, {
      roster,
      decisions: [{ id: 'd1', sessionParticipantId: 'participant:p1', zoomName: 'Unknown', action: 'guest' }],
      onRevert,
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Revert' }));
    expect(onRevert).toHaveBeenCalledWith('d1');
  });

  it('collapses multiple pending changes for one participant into earliest to latest', () => {
    render(NameMatchingPanel, { rows: [{ entityId: 'p1', sessionParticipantId: 'p1', personId: 11, matchStatus: 'matched' }], roster: [...roster, { personId: 12, canonicalName: 'A' }], decisions: [], nameChanges: [
      { id: 'n1', sessionParticipantId: 'p1', previousScreenName: 'A', nextScreenName: 'B', timestamp: '2026-01-01T10:00:00Z' },
      { id: 'n2', sessionParticipantId: 'p1', previousScreenName: 'B', nextScreenName: 'C', timestamp: '2026-01-02T10:00:00Z' },
    ] });
    expect(screen.getAllByText('A → C')).toHaveLength(1);
    expect(screen.getByTestId('name-matching-panel')).toBeTruthy();
  });

  it.each([
    { zoomName: 'Ada Lovelace', button: 'Match Ada Lovelace', decision: { action: 'match', personId: 10 } },
    { zoomName: 'Unknown', button: 'Mark Guest', decision: { action: 'guest' } },
    { zoomName: 'Ada Lovelace & Grace Hopper', button: 'Split Shared (2)', decision: { action: 'split', splitPersonIds: [10, 11] } },
  ])('$button submits the session participant ID of an unmatched row', async ({ zoomName, button, decision }) => {
    const onDecision = vi.fn(async () => {});
    render(NameMatchingPanel, { rows: [{ entityId: 'participant:p1', sessionParticipantId: 'p1', zoomName, matchStatus: 'unmatched' }], roster, decisions: [], onDecision });
    await fireEvent.click(screen.getByRole('button', { name: button }));
    expect(onDecision).toHaveBeenCalledWith(expect.objectContaining({ ...decision, sessionParticipantId: 'p1' }));
  });
});
// @vitest-environment happy-dom
