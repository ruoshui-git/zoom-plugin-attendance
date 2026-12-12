<script lang="ts">
  import { onDestroy, tick } from "svelte";
  import { settings } from "../stores";
  import { filterRowsByTag } from "../record-tools";
  import { applyFilterDragEnd, createFilterDropScheduler, filterDragList, filterSortableId, sortGroupsByProfilePatterns, sortAttendanceRows, rowMatchesSearch, cameraKey, type AttendanceSort, type AttendanceSortKey } from "../attendance-filters";
  import { compareGroupCodes, groupDisplay, groupIdentity, matchesGroupSearch } from "../group-label";
  import type { RosterGroup } from "../models";
  import { DragDropProvider, DragOverlay, getDragDropManager, PointerSensor } from "@dnd-kit/svelte";
  import { createDeepSignal } from "@dnd-kit/svelte/utilities";
  import { PointerActivationConstraints, type DragEndEvent } from "@dnd-kit/dom";
  import { createSortable } from "@dnd-kit/svelte/sortable";
  import { move } from "@dnd-kit/helpers";
  import Tooltip from "./Tooltip.svelte";
  import ToggleSwitch from "./ToggleSwitch.svelte";
  export let rows: any[] = [];
  export let roster: any[] = [];
  export let configGroups: RosterGroup[] = [];
  export let profile: any = null;
  export let mode = "generic";
  export let language = "en";
  export let initiallyOpen = true;
  export let activeFilter = "";
  export let ascending = true;
  export let cameraBasis: "now" | "ever" = "ever";
  export let generatePinyin = false;
  export let onRows: (rows: any[]) => void = () => {};
  export let onActiveFilterChange: (filter: string) => void = () => {};
  export let onSortChange: (sort: AttendanceSort) => void = () => {};
  let sortKey: AttendanceSortKey = 'name';
  let disabledSections: string[] = [];
  let filterOpen = initiallyOpen, appliedFilterDefault = !initiallyOpen;
  let sectionOrder = ["expectation", "group", "camera"], expectationOrder = ["expected", "unexpected"], groupOrder: string[] = [], cameraOrder = ["on", "off", "unknown"], selectedCamera = ["on", "off", "unknown"];
  let groupNames: string[] = [], previousGroups: string[] = [], lastProfileId: string | undefined, manualGroupOrder = false, expectations = ["expected", "unexpected"], selectedGroups: string[] = [];
  let expectationOpen = true, groupOpen = true, cameraOpen = true, search = "", groupSearch = "";
  const sensors = [PointerSensor.configure({ activationConstraints: [new PointerActivationConstraints.Distance({ value: 5 })] })];
  $: t = (zh: string, en: string) => language.startsWith("zh") ? zh : en;
  const cameraLabel = (key: string) => key === 'on' ? (cameraBasis === 'now' ? t('摄像头开','Camera on') : t('开过摄像头','Turned on')) : key === 'off' ? (cameraBasis === 'now' ? t('摄像头关','Camera off') : t('从未开启','Never on')) : t('无数据','No data');
  $: rosterMode = mode === "roster" && (roster.length > 0 || rows.some((row) => groupIdentity(row.group)));
  $: groupNames = [...new Set([
    ...configGroups.map((group) => groupIdentity(group.code)),
    ...roster.map((person) => groupIdentity(person.group)),
    ...rows.map((row) => groupIdentity(row.group)),
  ])];
  $: profileGroupOrder = profile?.groupSortOrder?.length ? sortGroupsByProfilePatterns(groupNames, profile.groupSortOrder) : [...groupNames].sort(compareGroupCodes);
  $: syncGroupOrder(profileGroupOrder, profile?.id);
  function keepGroupOrder(order: string[], available: string[]) {
    return [...order.filter((code) => available.includes(code)), ...available.filter((code) => !order.includes(code))];
  }
  function syncGroupOrder(defaultOrder: string[], profileId?: string) {
    if (profileId !== lastProfileId) {
      lastProfileId = profileId;
      manualGroupOrder = false;
    }
    const next = manualGroupOrder ? keepGroupOrder(groupOrder, defaultOrder) : defaultOrder;
    if (next.length !== groupOrder.length || next.some((code, index) => code !== groupOrder[index])) groupOrder = next;
  }
  $: syncGroups(groupNames);
  function syncGroups(codes: string[]) {
    selectedGroups = codes.filter((group) => selectedGroups.includes(group) || !previousGroups.includes(group));
    previousGroups = codes;
  }
  $: if ($settings.filterDefaultsClosed !== appliedFilterDefault) { appliedFilterDefault = $settings.filterDefaultsClosed; filterOpen = !$settings.filterDefaultsClosed; }
  $: sort = { key: sortKey, ascending };
  $: onSortChange(sort);
  $: sortedRows = sortAttendanceRows(rows, { sectionOrder: visibleSections, disabledSections, groups: groupOrder, expectations: expectationOrder, cameras: cameraOrder, selectedGroups, selectedExpectations: expectations, selectedCameras: selectedCamera, cameraBasis, generatePinyin, sort });
  $: filteredRows = filterRowsByTag(sortedRows, activeFilter).filter((r: any) =>
    (disabledSections.includes('camera') || selectedCamera.includes(cameraKey(r, cameraBasis))) &&
    (!rosterMode || disabledSections.includes('group') || selectedGroups.includes(groupIdentity(r.group))) &&
    (!rosterMode || disabledSections.includes('expectation') || expectations.includes(r.isExpected === false ? "unexpected" : "expected")) &&
    rowMatchesSearch(r, search, rosterMode ? configGroups : undefined, language));
  $: onRows(filteredRows);
  let dropVersions: Record<string, number> = { section: 0, group: 0, expectation: 0, camera: 0 };
  let filterBody: HTMLDivElement;
  let focusAtDragStart: Element | null = null;
  const dropScheduler = createFilterDropScheduler();
  onDestroy(dropScheduler.cancel);

  function handleDragStart() {
    dropScheduler.cancel();
    focusAtDragStart = filterBody.ownerDocument.activeElement;
  }

  const handleDragEnd: DragEndEvent = (event, manager) => {
    const list = filterDragList(event.operation.source?.type);
    if (!list) return;

    const current = { sections: sectionOrder, groups: groupOrder, expectations: expectationOrder, cameras: cameraOrder };
    const profileId = profile?.id;
    const next = applyFilterDragEnd(current, event, move, visibleSections);
    const body = filterBody;
    const initialFocus = focusAtDragStart;
    focusAtDragStart = null;

    // Optimistic sorting moves DOM nodes. Rebuild the affected list after drop feedback releases them.
    dropScheduler.schedule(() => {
      if (filterBody !== body) return;
      const doc = body.ownerDocument;
      const active = doc.activeElement === doc.body ? initialFocus : doc.activeElement;
      const focusId = active && filterBody.contains(active) &&
        (list === 'section' || active.closest('.chip-filters')?.getAttribute('data-filter-list') === list)
        ? active.getAttribute('data-filter-focus') : null;

      if (list === 'section' && sectionOrder === current.sections) sectionOrder = next.sections;
      if (list === 'group' && profile?.id === profileId && next.groups.some((code, index) => code !== current.groups[index])) {
        groupOrder = keepGroupOrder(next.groups, groupOrder);
        manualGroupOrder = true;
      }
      if (list === 'expectation' && expectationOrder === current.expectations) expectationOrder = next.expectations;
      if (list === 'camera' && cameraOrder === current.cameras) cameraOrder = next.cameras ?? current.cameras;
      dropVersions[list] += 1;

      if (focusId) {
        void tick().then(() => {
          if (doc.activeElement !== doc.body || !manager.dragOperation.status.idle) return;
          const controls = filterBody?.querySelectorAll<HTMLElement>('[data-filter-focus]');
          if (!controls) return;
          Array.from(controls).find((control) => control.dataset.filterFocus === focusId)?.focus({ preventScroll: true });
        });
      }
    });
  };
  // Roster mode shows scope (when anyone is out of scope), groups and camera; generic mode only camera.
  $: visibleSections = sectionOrder.filter((section) => section === "camera" || (rosterMode && (section !== "expectation" || rows.some((row: any) => row.isExpected === false))));
  $: cameraCounts = rows.reduce((counts: Record<string, number>, row: any) => { const key = cameraKey(row, cameraBasis); counts[key] = (counts[key] || 0) + 1; return counts; }, {});
  $: sectionSummaries = visibleSections.map((section) => `${sectionTitle(section)} ${disabledSections.includes(section) ? t('已停用', 'Off') : section === 'group' ? `${selectedGroups.length}/${groupNames.length}` : section === 'camera' ? `${selectedCamera.length}/3` : `${expectations.length}/2`}`);
  $: sectionTitle = (section: string) => section === "group" ? t("分组筛选", "Groups") : section === "camera" ? t("摄像头筛选", "Camera") : t("范围筛选", "Roster Scope");
  $: sortLabels = { firstJoin: t('首次加入', 'First join'), lastSeen: t('最后进入/退出', 'Last entry/exit'), minutes: t('在线分钟', 'Minutes') };
  $: sortButtonLabel = sortKey === 'name' ? (ascending ? 'A→Z' : 'Z→A') : `${sortLabels[sortKey]} ${ascending ? '↑' : '↓'}`;
  $: sortTooltip = sortKey === 'name' ? t('切换姓名排序方向', 'Toggle name sort direction') : t('切换排序方向', 'Toggle sort direction');
  $: chipLabel = (section: string, value: string, counts: Record<string, number>) => section === 'camera'
    ? `${cameraLabel(value)} · ${counts[value] || 0}`
    : section === 'expectation' ? (value === 'expected' ? t('应到成员','Expected Roster') : t('范围外成员','Unexpected Roster')) : groupDisplay(value, configGroups, language).label;
  $: chipTooltip = (section: string, value: string) => {
    if (section === 'group') return groupDisplay(value, configGroups, language).name;
    const reorder = t('拖动排序','Drag to reorder');
    if (section !== 'camera' || value !== 'unknown') return reorder;
    const noData = cameraBasis === 'now'
      ? t('不在会中，或 Zoom 未报告摄像头状态','Not in the meeting, or Zoom did not report camera state')
      : t('此记录没有此人的摄像头数据','This record has no camera data for this person');
    return `${cameraLabel(value)} — ${noData} · ${reorder}`;
  };
  function toggleChip(section: string, value: string) {
    const selected = section === 'group' ? selectedGroups : section === 'camera' ? selectedCamera : expectations;
    const next = selected.includes(value) ? selected.filter((item) => item !== value) : [...selected, value];
    if (section === 'group') selectedGroups = next;
    else if (section === 'camera') selectedCamera = next;
    else expectations = next;
  }
  $: sectionOpen = (section: string) => section === "group" ? groupOpen : section === "camera" ? cameraOpen : expectationOpen;
  function toggleSection(section: string) { if (section === "group") groupOpen = !groupOpen; else if (section === "camera") cameraOpen = !cameraOpen; else expectationOpen = !expectationOpen; }
  function isSectionDisabled(section: string) {
    return disabledSections.includes(section);
  }
  function setSectionEnabled(section: string, enabled: boolean) {
    disabledSections = enabled ? disabledSections.filter((item) => item !== section) : [...disabledSections, section];
  }
  /** Back to the default Name A→Z sort (used when the sorted column is hidden). */
  export function resetSort() { sortKey = 'name'; ascending = true; }
  export function selectSort(key: AttendanceSortKey) {
    ascending = key === sortKey ? !ascending : key !== 'minutes';
    sortKey = key;
  }
  function setAllOpen(open: boolean) { expectationOpen = open; groupOpen = open; cameraOpen = open; }
  function reset() { dropScheduler.cancel(); activeFilter = ""; onActiveFilterChange(""); expectations = ["expected", "unexpected"]; expectationOrder = ["expected", "unexpected"]; selectedCamera = ["on", "off", "unknown"]; cameraOrder = ["on", "off", "unknown"]; selectedGroups = [...groupNames]; manualGroupOrder = false; groupOrder = [...profileGroupOrder]; sectionOrder = ["expectation", "group", "camera"]; disabledSections = []; search = ""; groupSearch = ""; sortKey = 'name'; ascending = true; }
  export function resetFilters() { reset(); }
</script>

<div class="result-bar" aria-live="polite"><span class="result-count">{t('当前显示', 'Showing')} <strong>{filteredRows.length}</strong> / {rows.length} {t('人', 'participants')}</span></div>
<div class="filter-panel" class:expanded={filterOpen}>
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
  <div class="filter-section-bar" role="button" aria-expanded={filterOpen} tabindex="0" onclick={() => filterOpen = !filterOpen} onkeydown={(event) => { if (event.target !== event.currentTarget) return; if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); filterOpen = !filterOpen; } }}>
    <span class="filter-toggle-btn"><span class="filter-toggle-icon">{filterOpen ? '▼' : '▶'}</span><span>{t('筛选与排序', 'Filters & Sort')} · {sectionSummaries.join(' · ')}</span></span>
    <div class="filter-section-actions" role="group" onclick={(event) => event.stopPropagation()}><Tooltip text={t('全部重置','Reset All')}><button class="filter-section-btn" aria-label={t('全部重置','Reset All')} onclick={reset}>↺</button></Tooltip><Tooltip text={t('全部展开','Expand All')}><button class="filter-section-btn" aria-label={t('全部展开','Expand All')} onclick={() => setAllOpen(true)}>⊞</button></Tooltip><Tooltip text={t('全部折叠','Collapse All')}><button class="filter-section-btn" aria-label={t('全部折叠','Collapse All')} onclick={() => setAllOpen(false)}>⊟</button></Tooltip></div>
  </div>
  {#if filterOpen}
    <div class="filter-panel-body" bind:this={filterBody}><div class="filter-name-search"><div class="filter-name-input-wrap"><input class="filter-name-input" aria-label={rosterMode ? t('搜索姓名或分组','Search names or groups') : t('搜索姓名','Search names')} placeholder={rosterMode ? t('姓名、拼音或分组…','Name, pinyin or group…') : t('姓名/拼音…','Name / pinyin…')} bind:value={search}/>{#if search}<Tooltip text={t('清除','Clear')}><button class="filter-name-clear" aria-label={t('清除','Clear')} onclick={() => search = ''}>✕</button></Tooltip>{/if}</div><Tooltip text={sortTooltip}><button class="sort-dir-btn" aria-label={sortKey === 'name' ? sortTooltip : `${sortButtonLabel} · ${sortTooltip}`} onclick={() => selectSort(sortKey)}>{sortButtonLabel}</button></Tooltip></div>
      <DragDropProvider {sensors} onDragStart={handleDragStart} onDragEnd={handleDragEnd}>
        {@const manager = getDragDropManager()}
        <!-- React to dnd-kit's idle transition before the next pointer event can start a drag. -->
        {@const status = createDeepSignal(() => manager.dragOperation.status)}
        {#key dropVersions.section}
          <div class="filter-sections" {@attach status.current?.idle ? () => dropScheduler.flush(manager.dragOperation.status.idle) : undefined}>
            {#each visibleSections as section, si (section)}
              {@const id = filterSortableId('section', section)}
              {@const sortable = createSortable({ id, data: { value: section }, get index() { return si; }, get disabled() { return visibleSections.length < 2; }, type: 'filter-section', accept: 'filter-section', group: 'filter-section' })}
              {@const chipOrder = section === 'group' ? groupOrder : section === 'camera' ? cameraOrder : expectationOrder}
              {@const selected = section === 'group' ? selectedGroups : section === 'camera' ? selectedCamera : expectations}
              {@const chipType = `filter-${section}`}
              {@const enabled = !disabledSections.includes(section)}
              <div class="section-wrapper" data-dragging={sortable.isDragging ? 'true' : undefined} data-over={sortable.isDropTarget ? 'true' : undefined} {@attach sortable.attach}>
                <section class="filter-group" data-section={section}>
                  <div class="filter-group-header">
                    {#if visibleSections.length > 1}
                      <Tooltip text={t('拖动排序','Drag to reorder')}>
                        <button class="drag-handle" data-filter-focus={`${id}:handle`} aria-label={t('拖动排序','Drag to reorder')} {@attach sortable.attachHandle}>⋮⋮</button>
                      </Tooltip>
                    {/if}
                    <button class="section-toggle" data-filter-focus={`${id}:toggle`} onclick={() => toggleSection(section)}>{sectionOpen(section) ? '▼' : '▶'} {sectionTitle(section)}</button>
                    <span class="section-count">{selected.length}/{section === 'group' ? groupNames.length : chipOrder.length}</span>
                    <Tooltip text={enabled ? t('停用筛选', 'Disable filter') : t('启用筛选', 'Enable filter')}>
                      <ToggleSwitch compact checked={enabled} ariaLabel={sectionTitle(section)} focusId={`${id}:enabled`} onChange={(checked) => setSectionEnabled(section, checked)} />
                    </Tooltip>
                  </div>
                  {#if sectionOpen(section)}
                    {#if section === "group"}
                      <input type="search" class="group-search" aria-label={t("搜索分组", "Search groups")}
                        placeholder={t("搜索代码或名称", "Search code or name")} bind:value={groupSearch} />
                    {/if}
                    {#key dropVersions[section]}
                      <div class="chip-filters" data-filter-list={section}>
                        {#each chipOrder as value, index (value)}
                          {@const chipId = filterSortableId(section, value)}
                          {@const chip = createSortable({ id: chipId, data: { value }, get index() { return index; }, get disabled() { return isSectionDisabled(section) || (section === "group" && Boolean(groupSearch.trim())); }, type: chipType, accept: chipType, group: chipType })}
                          <span class="chip-wrapper" hidden={section === "group" && !matchesGroupSearch(value, configGroups, groupSearch, language)} {@attach chip.attach}>
                            <Tooltip text={enabled ? chipTooltip(section, value) : ''}>
                              <button class="filter-chip" class:active={enabled && selected.includes(value)} class:dragging-shadow={chip.isDragging} disabled={!enabled} data-filter-focus={chipId} {@attach chip.attachHandle} onclick={() => toggleChip(section, value)}>
                                <span class="chip-grip" aria-hidden="true">⋮⋮</span>{chipLabel(section, value, cameraCounts)}
                              </button>
                            </Tooltip>
                          </span>
                        {/each}
                      </div>
                    {/key}
                  {/if}
                </section>
              </div>
            {/each}
          </div>
        {/key}
        <DragOverlay>
          {#snippet children(source)}
            {@const list = filterDragList(source.type)}
            {@const value = source.data?.value}
            {#if list === 'section'}
              <div class="section-overlay-card"><span class="section-overlay-handle" aria-hidden="true">⋮⋮</span><span class="section-overlay-expand" aria-hidden="true">▶</span><span class="section-overlay-title">{sectionTitle(value)}</span></div>
            {:else if list}
              <div class="filter-chip active drag-copy"><span class="chip-grip" aria-hidden="true">⋮⋮</span>{chipLabel(list, value, cameraCounts)}</div>
            {/if}
          {/snippet}
        </DragOverlay>
      </DragDropProvider>
    </div>
  {/if}
</div>

<style>
  .group-search { margin: 4px 8px 0; width: calc(100% - 16px); }
  .chip-wrapper[hidden] { display: none; }
  .chip-wrapper{display:inline-flex}
  .filter-chip:disabled{opacity:.5;cursor:default;touch-action:auto}
  .result-bar{display:flex;align-items:center;gap:8px;margin:6px 0}.result-count{font-size:13px;color:var(--muted);font-weight:500}.result-count strong{color:var(--accent);font-weight:650}
  .filter-panel{margin:5px 0 8px;border:1px solid var(--line);border-radius:var(--radius-md);overflow:hidden;background:var(--surface)}.filter-panel-body{background:var(--surface)}
  .filter-section-bar{display:flex;align-items:center;justify-content:space-between;padding:6px 9px;background:var(--surface-soft);cursor:pointer}.filter-panel.expanded .filter-section-bar{border-bottom:1px solid var(--line)}.filter-section-bar:hover{background:var(--accent-soft)}.filter-toggle-btn{display:flex;align-items:center;gap:7px;font-size:12px;font-weight:650;color:var(--text)}.filter-toggle-icon{width:10px;text-align:center;font-size:9px;color:var(--muted)}.filter-section-actions{display:flex;gap:3px}.filter-section-btn,.sort-dir-btn{min-width:27px;height:27px;min-height:27px;padding:0 7px;border:1px solid var(--line);border-radius:var(--radius-sm);background:var(--surface);color:var(--text);font-size:12px}.filter-section-btn:hover,.sort-dir-btn:hover{border-color:var(--accent);color:var(--accent)}
  .filter-name-search{display:flex;align-items:center;gap:6px;padding:7px 9px;border-bottom:1px solid var(--line);background:var(--surface-soft)}.filter-name-input-wrap{position:relative;flex:1}.filter-name-input{width:100%;padding-right:28px!important}.filter-name-clear{position:absolute;right:4px;top:50%;transform:translateY(-50%);min-height:22px;padding:2px 4px;border:0;background:transparent;color:var(--muted)}
  .section-wrapper{position:relative}.section-wrapper[data-dragging="true"]{opacity:.35}.section-wrapper[data-over="true"]::before{content:"";position:absolute;inset:0 0 auto;height:2px;background:var(--accent);pointer-events:none;z-index:2}.filter-group{position:relative;border-bottom:1px solid var(--line);padding:0 9px 7px}.section-wrapper:last-of-type .filter-group{border-bottom:0}.filter-group-header{display:flex;align-items:center;gap:6px;min-height:32px}.drag-handle{min-height:23px;padding:0 4px;border:0;background:transparent;color:var(--muted);cursor:grab;touch-action:none}.drag-handle:active{cursor:grabbing}.section-toggle{min-height:25px;padding:2px 4px;border:0;background:transparent;font-size:11px;font-weight:650}.section-count{margin-left:auto;color:var(--muted);font-size:10px}.chip-filters{display:flex;gap:6px;flex-wrap:wrap;padding:3px 4px}.filter-chip{min-height:27px;padding:4px 10px;border:1px solid var(--line);border-radius:999px;background:var(--surface);color:var(--text-secondary,#3d3d56);font-size:11px;touch-action:none;cursor:grab;display:inline-flex;align-items:center;gap:4px}.filter-chip:active{cursor:grabbing}.chip-grip{font-size:10px;color:color-mix(in srgb,var(--muted) 60%,transparent);line-height:1}.filter-chip:hover .chip-grip,.filter-chip:focus-visible .chip-grip,.filter-chip:active .chip-grip{color:var(--accent)}.filter-chip.active{border-color:color-mix(in srgb,var(--accent) 42%,white);background:var(--accent-soft);color:var(--accent)}.filter-chip.dragging-shadow{border-style:dashed;opacity:.35;color:transparent}.filter-chip.dragging-shadow>*{visibility:hidden}.filter-chip.drag-copy{border:1px dashed var(--accent);box-shadow:var(--shadow-card);opacity:.9}.section-overlay-card{display:flex;align-items:center;gap:6px;min-height:30px;padding:5px 8px;border:1px solid var(--line);border-radius:0;background:var(--surface);color:var(--text);font-size:12px;font-weight:600;box-shadow:var(--shadow-card)}.section-overlay-handle{font-size:11px;letter-spacing:-1px;color:var(--muted);line-height:1}.section-overlay-expand{width:10px;text-align:center;font-size:9px;color:var(--muted)}
</style>
