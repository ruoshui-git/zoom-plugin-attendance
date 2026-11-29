import pinyin from 'tiny-pinyin';

/** Use the same toneless transliteration as the original AttendFlow app. */
export function buildPinyin(name: string): string {
  return pinyin.convertToPinyin(name, '', true).toLowerCase();
}

export function normalizeSearchName(value: string): string {
  return value.trim().toLowerCase().replace(/[\s　]+/g, '').replace(/[()（）[\]【】{}<>《》"'“”‘’.,，。!！?？、:：;；\-_]/g, '');
}

/** Match a normalized query against display names and any stored spellings. */
export function matchesNameSearch(needle: string, names: unknown[], spellings: unknown[] = []): boolean {
  return !needle
    || spellings.some((value) => typeof value === 'string' && normalizeSearchName(value).includes(needle))
    || names.some((name) => typeof name === 'string'
      && (normalizeSearchName(name).includes(needle)
        || (/[^\x00-\x7F]/.test(name) && normalizeSearchName(buildPinyin(name)).includes(needle))));
}
