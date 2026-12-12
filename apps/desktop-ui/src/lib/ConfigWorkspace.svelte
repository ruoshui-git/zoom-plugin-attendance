<script lang="ts">
  import Tooltip from "./common/Tooltip.svelte";
  import { importFieldLabel } from "./import-field-labels";
  import { onMount } from "svelte";
  import FormActions from "./common/FormActions.svelte";
  import RosterPicker from "./common/RosterPicker.svelte";
  import GroupPicker from "./common/GroupPicker.svelte";
  import GroupCode from "./common/GroupCode.svelte";
  import ImportWorkflowPanel from "./common/ImportWorkflowPanel.svelte";
  import { confirmDialog } from "./ui";
  import { GroupApiError, loadConfig, reloadGroupConfiguration, saveConfig, saveRosterGroups } from "./api";
  import { tick } from "svelte";
  import ImportPreviewSummary from "./common/ImportPreviewSummary.svelte";
  import { toast } from "./toast";
  import { busyKeys, runBusy } from "./busy";
  import { buildPinyin, normalizeSearchName } from "./name-search";
  import { groupIdentity, matchesGroupSearch } from "./group-label";
  import type { RosterGroup, RosterPerson } from "./models";
  $: saving = $busyKeys.has(`config-${tab}-save`);
  $: deleting = $busyKeys.has(`config-${tab}-delete`);
  $: bulkSaving = $busyKeys.has(`config-${tab}-bulk-save`);
  $: bulkDeleting = $busyKeys.has(`config-${tab}-bulk-delete`);
  $: exporting = $busyKeys.has(`config-${tab}-export`);
  export let language = "en";
  export let exportLanguage = "en";
  export let roster: any[] = [];
  export let groups: RosterGroup[] = [];
  export let aliases: any[] = [];
  export let rosterRevision = 0;
  export let groupsRevision = 0;
  export let aliasesRevision = 0;
  export let onSaved: () => void = () => {};
  export let activeTab: "roster" | "aliases" = "roster";
  $: tab = activeTab;
  let bulkMode = false;
  let filters: Record<string, string> = {};
  let combinedSearch = "";
  let sortKey = "personId";
  let descending = false;
  let selected: (number | string)[] = [];
  let form: any = null;
  let editing = -1;
  let rosterGroupPicked = false;
  type RosterFields = Pick<RosterPerson, "canonicalName" | "pinyin" | "active" | "group">;
  type PersonIdentity = Pick<RosterPerson, "canonicalName" | "createdAt">;
  const selectedRoster = new Map<number, PersonIdentity>();
  let rosterDraft: { original: RosterFields & PersonIdentity; personId?: number; replaced: boolean };
  let bulkDraft: { ids: (number | string)[]; people: Map<number, PersonIdentity> };
  let autoPinyin = true;
  let error = "";
  let bulkOpen = false,
    bulkGroup: string | null = null,
    bulkActive = "",
    bulkPerson = "",
    bulkNotes = "";
  let importText = "";
  let preview: any = null;
  let importType = "";
  let pasteOpen = false;
  let importBytes: number[] | null = null;
  let file: HTMLInputElement;
  let previewHeading: HTMLHeadingElement;
  $: changes = preview?.changes || [];
  $: applicableCount = changes.filter((c: any) => !["reject", "rejected"].includes(String(c.action || c.status).toLowerCase()) && c.rejected !== true).length;
  function fields(value: any, before?: any) {
    if (!value || typeof value !== "object") return [];
    return Object.entries(value).filter(([key, val]) => key !== "id" && key !== "personId" && (!before || JSON.stringify(before[key]) !== JSON.stringify(val)));
  }
  const display = (v: any) => v == null || v === "" ? "—" : Array.isArray(v) ? v.join(", ") : typeof v === "boolean" ? (v ? t("是", "Yes") : t("否", "No")) : String(v);
  async function focusPreview() { await tick(); previewHeading?.scrollIntoView({ behavior: "smooth", block: "start" }); previewHeading?.focus(); }
  onMount(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !preview) return;
      const layers = Array.from(document.querySelectorAll<HTMLElement>("[role=dialog][aria-modal=true]"));
      if (layers.length) return;
      event.preventDefault(); event.stopImmediatePropagation(); preview = null;
    };
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  });
  const zh = () => language.startsWith("zh");
  const t = (c: string, e: string) => (zh() ? c : e);
  function importActionLabel(action: unknown) {
    switch (String(action).toLowerCase()) {
      case "add": case "added": case "create": case "created": return t("新增", "Add");
      case "update": case "updated": return t("更新", "Update");
      case "remove": case "removed": case "delete": case "deleted": return t("删除", "Delete");
      case "reject": case "rejected": return t("拒绝", "Reject");
      default: return t("未知", "Unknown");
    }
  }
  const rowKey = (r: any) =>
    tab === "roster" ? r.personId : (r.id ?? (r.zoomName || r.alias));
  function selectRows(rows: any[]) {
    selected = rows.map(rowKey);
    selectedRoster.clear();
    if (tab === "roster") {
      for (const row of rows) selectedRoster.set(row.personId, row);
    }
  }
  function toggleSelected(row: any, checked: boolean) {
    const id = rowKey(row);
    selected = checked ? [...selected, id] : selected.filter((key) => key !== id);
    if (tab === "roster") {
      if (checked) selectedRoster.set(row.personId, row);
      else selectedRoster.delete(row.personId);
    }
  }
  $: data = (tab === "roster" ? roster : aliases)
    .filter((x: any) => {
      const term = normalizeSearchName(combinedSearch);
      if (tab === "roster" && combinedSearch.trim()
        && !matchesGroupSearch(x.group, groups, combinedSearch, language)
        && !(term && [x.personId, x.canonicalName, x.pinyin].some((value) => normalizeSearchName(String(value ?? "")).includes(term)))) return false;
      const values =
        tab === "roster"
          ? [
              x.personId,
              x.canonicalName,
              x.pinyin,
              x.group,
              x.active === false ? "no 否 停用" : "yes 是 启用",
            ]
          : [
              x.zoomName || x.alias,
              x.personId,
              roster.find((p: any) => p.personId === x.personId)?.canonicalName,
              x.notes,
              x.lastUsedAt || "Unused",
            ];
      return values.every(
        (v: any, i: number) =>
          !filters[String(i)] ||
          (tab === "roster" && i === 3
            ? matchesGroupSearch(v, groups, filters[String(i)], language)
            : tab === "roster" && i === 2
            ? normalizeSearchName(String(v ?? "")).includes(normalizeSearchName(filters[String(i)]))
            : String(v ?? "")
            .toLowerCase()
            .includes(filters[String(i)].trim().toLowerCase())),
      );
    })
    .sort(
      (a: any, b: any) =>
        String(a[sortKey] ?? "").localeCompare(
          String(b[sortKey] ?? ""),
          undefined,
          { numeric: true },
        ) * (descending ? -1 : 1),
    );
  async function save(key: string, value: any, revision: number) {
    await saveConfig(key, value, revision);
    if (key !== "roster") onSaved();
  }
  async function createGroup(code: string) {
    try {
      await saveRosterGroups([...groups, { code, name: "" }], groupsRevision);
      await tick();
    } catch (cause) {
      if (cause instanceof GroupApiError && cause.data.error === "stale_revision") {
        await loadConfig();
        throw Error(t("分组已刷新。请再次查看分组后重试。", "Groups reloaded. Review the options and try again."));
      }
      throw cause;
    }
  }
  function open(item?: any, index = -1) {
    editing = index;
    form = item
      ? { ...item }
      : {
          ...(tab === "roster"
            ? { canonicalName: "", pinyin: "", group: "", active: true }
            : { zoomName: "", personId: "", notes: "" }),
        };
    if (tab === "roster") {
      rosterGroupPicked = false;
      autoPinyin = !form.pinyin?.trim();
      if (autoPinyin) form.pinyin = buildPinyin(form.canonicalName.trim());
      rosterDraft = { original: { ...form }, personId: item?.personId, replaced: false };
    }
    error = "";
  }
  function updateCanonicalName(event: Event) {
    form.canonicalName = (event.currentTarget as HTMLInputElement).value;
    if (autoPinyin) form.pinyin = buildPinyin(form.canonicalName.trim());
  }
  function samePerson(original: PersonIdentity, current: PersonIdentity) {
    return original.canonicalName.trim() === current.canonicalName.trim() && (original.createdAt || "") === (current.createdAt || "");
  }
  function checkRosterTarget(current: RosterPerson | undefined) {
    if (current && !samePerson(rosterDraft.original, current)) rosterDraft.replaced = true;
    if (rosterDraft.replaced) throw Error(t("此人员已被替换或更名。请重新打开花名册条目。", "This person was replaced or renamed. Reopen the roster entry to review it."));
    if (!current) throw Error(t("此人员已被删除。", "This person was deleted."));
  }
  function checkGroupSelection(group: string | null) {
    const code = groupIdentity(group);
    if (code && !groups.some((entry) => groupIdentity(entry.code) === code)) {
      throw Error(t(`分组“${code}”已不存在。请重新选择分组。`, `Group “${code}” no longer exists. Choose a group again.`));
    }
  }
  async function submitRoster() {
    const rows = roster;
    const revision = rosterRevision;
    const { original, personId } = rosterDraft;
    const current = personId === undefined ? undefined : rows.find((row) => row.personId === personId);
    if (personId !== undefined) checkRosterTarget(current);
    const patch: Partial<RosterFields> = {};
    if (!current || form.canonicalName !== original.canonicalName) {
      const name = form.canonicalName.trim();
      if (!name) throw Error(t("姓名不能为空", "Canonical name is required"));
      patch.canonicalName = name;
    }
    if (!current || form.pinyin !== original.pinyin || (patch.canonicalName && autoPinyin)) {
      patch.pinyin = form.pinyin?.trim() ? form.pinyin : buildPinyin(patch.canonicalName ?? current?.canonicalName ?? "");
    }
    if (!current || form.active !== original.active) patch.active = form.active;
    const changedGroup = !current || groupIdentity(form.group) !== groupIdentity(original.group);
    if (changedGroup || rosterGroupPicked) checkGroupSelection(form.group);
    if (changedGroup) {
      patch.group = groupIdentity(form.group);
    }
    const now = new Date().toISOString();
    const updated = {
      ...current,
      ...patch,
      personId: personId ?? Math.max(0, ...rows.map((row) => row.personId || 0)) + 1,
      ...(!current ? { createdAt: now } : {}),
      updatedAt: now,
    };
    await save("roster", current ? rows.map((row) => row.personId === personId ? updated : row) : [...rows, updated], revision);
  }
  async function submit() {
    error = "";
    try {
      const key = tab;
      await runBusy(`config-${key}-save`, async () => {
        if (key === "roster") await submitRoster();
        else {
          const rows = [...aliases];
          form.zoomName = form.zoomName.trim();
          if (!form.zoomName) throw Error(t("昵称不能为空", "Nickname is required"));
          if (!roster.some((row) => Number(row.personId) === Number(form.personId))) {
            throw Error(t("请选择花名册人员", "Choose a roster person"));
          }
          if (aliases.some((row, index) => index !== editing &&
              (row.zoomName || row.alias).toLowerCase() === form.zoomName.toLowerCase())) {
            throw Error(t("昵称已存在", "Nickname already exists"));
          }
          form.personId = Number(form.personId);
          if (editing < 0) rows.push(form);
          else rows[editing] = form;
          await save(key, rows, aliasesRevision);
        }
        form = null;
        toast.success(editing < 0 ? (key === "roster" ? t("花名册已添加。", "Roster row added.") : t("名称匹配已添加。", "Name matching added.")) : (key === "roster" ? t("花名册已更新。", "Roster row updated.") : t("名称匹配已更新。", "Name matching updated.")));
      });
    } catch (e: any) {
      error = e.message;
      toast.error(`${t("保存失败：", "Save failed: ")}${e.message}`);
    }
  }
  async function remove(item: any) {
    const isRoster = tab === "roster";
    const impact = isRoster
      ? aliases.filter((a: any) => a.personId === item.personId).length
      : 0;
    if (
      !(await confirmDialog({
        title: t("确认删除", "Confirm deletion"),
        message: isRoster
          ? t(
              `删除 ${item.canonicalName} 并同时删除 ${impact} 个昵称？`,
              `Delete ${item.canonicalName} and its ${impact} aliases?`,
            )
          : t(
              `删除昵称 ${item.zoomName}？`,
              `Delete nickname ${item.zoomName}?`,
            ),
        destructive: true,
      }))
    )
      return;
    try {
      await runBusy(`config-${tab}-delete`, async () => { if (isRoster) {
        checkRosterTarget(roster.find((row) => row.personId === rosterDraft.personId));
        await save("roster", roster.filter((row) => row.personId !== rosterDraft.personId), rosterRevision);
      }
      else
        await save(
          "aliases",
          aliases.filter((x: any) => x !== item),
          aliasesRevision,
        );
        toast.success(isRoster ? t(`已删除 1 位花名册人员，并级联删除 ${impact} 条昵称匹配。`, `Deleted 1 roster person and ${impact} linked name match(es).`) : t("名称匹配已删除。", "Name matching deleted."));
      });
    } catch (e: any) {
      error = e.message;
      toast.error(`${t("删除失败：", "Delete failed: ")}${e.message}`);
    }
  }
  function bulkEdit() {
    error = "";
    bulkGroup = null;
    bulkActive = "";
    bulkPerson = "";
    bulkNotes = "";
    bulkDraft = { ids: [...selected], people: new Map(selectedRoster) };
    bulkOpen = true;
  }
  async function applyBulk() {
    error = "";
    try {
      await runBusy(`config-${tab}-bulk-save`, async () => {
        const isRoster = tab === "roster";
        const ids = isRoster ? bulkDraft.ids : selected;
        if (!ids.length) return;
        if (isRoster) {
          const rows = roster;
          const revision = rosterRevision;
          const current = new Map(rows.map((row) => [row.personId, row]));
          const missing = ids.filter((id) => !current.has(Number(id)));
          const replaced = ids.filter((id) => {
            const before = bulkDraft.people.get(Number(id));
            const after = current.get(Number(id));
            return after && (!before || !samePerson(before, after));
          });
          const removed = new Set([...missing, ...replaced]);
          if (removed.size) {
            selected = selected.filter((id) => !removed.has(id));
            for (const id of removed) selectedRoster.delete(Number(id));
            bulkDraft.ids = ids.filter((id) => !removed.has(id));
            if (replaced.length) throw Error(t(`所选人员已变更（${[...removed].join(", ")}）。请核对剩余人员。若要编辑新条目，请重新选择。`, `Selected people changed (${[...removed].join(", ")}). Review the remaining selection. Select the new entries again to edit them.`));
            throw Error(t(`所选人员已被删除（${missing.join(", ")}）。请查看剩余选择。`, `Selected people were deleted (${missing.join(", ")}). Review the remaining selection.`));
          }
          checkGroupSelection(bulkGroup);
          await save("roster", rows.map((row) => ids.includes(row.personId) ? {
            ...row,
            ...(bulkGroup !== null ? { group: groupIdentity(bulkGroup) } : {}),
            ...(bulkActive ? { active: bulkActive === "true" } : {}),
          } : row), revision);
        } else {
          await save("aliases", aliases.map((row) => ids.includes(rowKey(row)) ? {
            ...row,
            ...(bulkPerson ? { personId: Number(bulkPerson) } : {}),
            ...(bulkNotes.trim() ? { notes: bulkNotes.trim() } : {}),
          } : row), aliasesRevision);
        }
        bulkOpen = false;
        toast.success(t(`已批量更新 ${ids.length} 位${isRoster ? "花名册人员" : "名称匹配"}。`, `Bulk updated ${ids.length} ${isRoster ? "roster row(s)" : "name match(es)"}.`));
      });
    } catch (e: any) {
      error = e.message;
      toast.error(`${t("批量更新失败：", "Bulk update failed: ")}${e.message}`);
    }
  }
  async function bulkDelete() {
    if (
      !selected.length ||
      !(await confirmDialog({
        title: t("确认删除", "Confirm deletion"),
        message: t(
          `删除所选 ${selected.length} 项？`,
          `Delete ${selected.length} selected items?`,
        ),
        destructive: true,
      }))
    )
      return;
    try {
      const count = selected.length;
      const cascadeCount = tab === "roster" ? aliases.filter((a: any) => selected.includes(a.personId)).length : 0;
      await runBusy(`config-${tab}-bulk-delete`, async () => { if (tab === "roster")
        await save(
          "roster",
          roster.filter((x: any) => !selected.includes(x.personId)),
          rosterRevision,
        );
      else
        await save(
          "aliases",
          aliases.filter((x: any) => !selected.includes(rowKey(x))),
          aliasesRevision,
        );
      selectRows([]);
      toast.success(tab === "roster" ? t(`已删除 ${count} 位花名册人员，并级联删除 ${cascadeCount} 条昵称匹配。`, `Deleted ${count} roster row(s) and ${cascadeCount} linked name match(es).`) : t(`已删除 ${count} 条名称匹配。`, `Deleted ${count} name match(es).`)); });
    } catch (e: any) {
      error = e.message;
      toast.error(`${t("批量删除失败：", "Bulk delete failed: ")}${e.message}`);
    }
  }
  async function exportCsv(ids: (number | string)[] = []) {
    await runBusy(`config-${tab}-export`, async () => { try {
    const lang = exportLanguage.startsWith("zh") ? "zh" : "en";
    const url = `/api/config/${tab}/export?language=${lang}${ids.length ? `&selected=${encodeURIComponent(ids.join("|"))}` : ""}`;
    const a = document.createElement("a");
    a.href = url;
    a.download = "";
    a.click();
    toast.success(ids.length ? t("已导出选中项。", "Selected items exported.") : tab === "roster" ? t("花名册已导出。", "Roster exported.") : t("名称匹配已导出。", "Name matching exported."));
    } catch (e: any) { toast.error(t("导出失败。", "Export failed.")); } });
  }
  async function previewImport() {
    try {
      const r = await fetch(`/api/config/${importType}/import/preview`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(
          importBytes ? { csvBytes: importBytes } : { csv: importText },
        ),
      });
      preview = await r.json();
      if (!r.ok) throw Error(preview.message || "Preview failed");
      await focusPreview();
    } catch (e: any) {
      error = e.message; toast.error(e.message);
    }
  }
  async function commitImport() {
    try {
      const r = await fetch(`/api/config/${importType}/import/commit`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          revision: preview.revision,
          value: preview.value,
          changes: preview.changes,
        }),
      });
      if (!r.ok) throw Error((await r.json()).message || "Import failed");
      preview = null;
      importText = "";
      importBytes = null;
      pasteOpen = false;
      if (importType === "roster") await reloadGroupConfiguration();
      else onSaved();
      toast.success(importType === "roster" ? t("花名册导入成功。", "Roster imported successfully.") : t("名称匹配导入成功。", "Name matching imported successfully."));
    } catch (e: any) {
      error = e.message; toast.error(e.message);
    }
  }
  async function readFile(e: Event) {
    const f = (e.target as HTMLInputElement).files?.[0];
    if (f) {
      importBytes = Array.from(new Uint8Array(await f.arrayBuffer()));
      importText = new TextDecoder("utf-8").decode(new Uint8Array(importBytes));
      pasteOpen = true;
    }
    (e.target as HTMLInputElement).value = "";
  }
  // Esc closes the edit form like AttendFlow's slide-over (an open confirm dialog or inner control takes it first).
  function closeFormOnEscape(event: KeyboardEvent) { if (event.key === "Escape" && form && !event.defaultPrevented) { event.preventDefault(); form = null; } }
</script>

<section class="panel config-workspace">
  <div class="panel-title">
    <h2>
      {tab === "roster"
        ? t("花名册", "Roster")
        : t("名称匹配", "Name Matching")}
    </h2>
    <div class="actions">
      <button class="primary" onclick={() => open()}>
        ＋ {tab === "roster"
          ? t("添加人员", "Add Person")
          : t("添加匹配", "Add Match")}
      </button><button
        onclick={() => {
          importType = tab;
          importText = "";
          importBytes = null;
          preview = null;
          pasteOpen = true;
        }}
      >
        {t("导入", "Import")}
      </button><button onclick={() => exportCsv()} disabled={exporting}>
        {exporting ? t("导出中…", "Exporting…") : t("导出", "Export")}
      </button><span class="count-pill">
        {tab === "roster" ? roster.length : aliases.length}
        {t("条记录", "records")}
      </span><button
        class="primary"
        onclick={() => {
          bulkMode = true;
        }}
      >
        {t("批量管理", "Bulk Select")}
      </button><input
        bind:this={file}
        type="file"
        accept=".csv,text/csv"
        hidden
        onchange={readFile}
      />
    </div>
  </div>
  {#if tab === "roster"}
    <div class="toolbar"><input type="search" bind:value={combinedSearch} aria-label={t("搜索花名册", "Search roster")}
      placeholder={t("搜索姓名、拼音、编号或分组", "Search name, pinyin, ID or group")} /></div>
  {/if}
  {#if bulkMode}<div class="toolbar">
      <button onclick={() => selectRows(data)}>
        {t("全选筛选结果", "Select all filtered")}
      </button><button onclick={bulkEdit} disabled={!selected.length}>
        {t("批量编辑", "Bulk edit")}
      </button><button
        class="danger"
        onclick={bulkDelete}
        disabled={!selected.length || bulkDeleting}
      >
        {bulkDeleting ? t("删除中…", "Deleting…") : t("批量删除", "Bulk delete")}
      </button><button
        onclick={() => exportCsv(selected)}
        disabled={!selected.length || exporting}
      >
        {exporting ? t("导出中…", "Exporting…") : t("导出所选", "Export selected")}
      </button><button
        onclick={() => {
          selectRows([]);
          bulkMode = false;
        }}
      >
        {t("退出批量管理", "Exit Bulk Select")}
      </button><span>
        {t(`已选择 ${selected.length} 项`, `${selected.length} selected`)}
      </span>
    </div>{/if}
  {#if error && !form && !bulkOpen && !preview}<p class="error">{error}</p>{/if}
  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          {#if bulkMode}<th
            ></th>{/if}{#each tab === "roster" ? ["ID", "Canonical Name", "Pinyin", "Group", "Active"] : ["Nickname", "ID", "Canonical Name", "Notes", "Last Used"] as h, i}<th>
              <button
                class="sort"
                onclick={() => {
                  sortKey =
                    tab === "roster"
                      ? [
                          "personId",
                          "canonicalName",
                          "pinyin",
                          "group",
                          "active",
                        ][i]
                      : [
                          "zoomName",
                          "personId",
                          "personId",
                          "notes",
                          "lastUsedAt",
                        ][i];
                  descending = !descending;
                }}
              >
                {t(
                  {
                    ID: "编号",
                    "Canonical Name": "姓名",
                    Pinyin: "拼音",
                    Group: "分组",
                    Active: "启用",
                    Nickname: "昵称",
                    Notes: "备注",
                    "Last Used": "最后使用",
                  }[h] || h,
                  h,
                ).toUpperCase()}
              </button><input
                class="col-filter"
                placeholder={t(
                  (tab === "roster"
                    ? ["筛选 ID", "筛选姓名", "筛选拼音", "筛选分组", "是/否"]
                    : ["筛选昵称", "筛选 ID", "筛选姓名", "筛选备注", "筛选最后使用"])[i],
                  (tab === "roster"
                    ? ["Filter ID", "Filter name", "Filter pinyin", "Filter group", "yes/no"]
                    : ["Filter nickname", "Filter ID", "Filter name", "Filter notes", "Filter last used"])[i],
                )}
                bind:value={filters[String(i)]}
              />
            </th>{/each}
        </tr>
      </thead><tbody>
        {#each data as item}<tr
            class="data-row"
            onclick={() =>
              open(item, (tab === "roster" ? roster : aliases).indexOf(item))}
            onkeydown={(event) =>
              event.key === "Enter" &&
              open(item, (tab === "roster" ? roster : aliases).indexOf(item))}
            tabindex="0"
          >
            {#if bulkMode}<td onclick={(event) => event.stopPropagation()}>
                <input
                  type="checkbox"
                  checked={selected.includes(rowKey(item))}
                  onchange={(e) => toggleSelected(item, e.currentTarget.checked)}
                />
              </td>{/if}{#if tab === "roster"}<td>{item.personId}</td><td
                title={item.canonicalName}
              >
                <b>{item.canonicalName}</b>
              </td><td>{item.pinyin || "—"}</td><td>
                <GroupCode code={item.group} {groups} {language} />
              </td><td>
                <i class:inactive={item.active === false} class="status-dot"
                ></i>
              </td>{:else}<td title={item.zoomName || item.alias}>
                {item.zoomName || item.alias}
              </td><td>{item.personId}</td><td>
                <b>
                  {roster.find((p: any) => p.personId === item.personId)
                    ?.canonicalName || "—"}
                </b>
              </td><td>{item.notes || "—"}</td><td>
                {item.lastUsedAt || t("未使用", "Unused")}
              </td>{/if}
          </tr>{:else}<tr>
            <td colspan={bulkMode ? 6 : 5} class="empty">
              {t("暂无数据", "No data")}
            </td>
          </tr>{/each}
      </tbody>
    </table>
  </div>
</section>
<svelte:window onkeydown={closeFormOnEscape} />
{#if form}<div class="overlay">
    <section class="slide-panel">
      <Tooltip text={t("关闭", "Close")}><button class="close" aria-label={t("关闭", "Close")} onclick={() => (form = null)}>×</button></Tooltip>
      <h2>
        {editing < 0 ? t("新增", "Add") : t("编辑", "Edit")}
        {tab === "roster"
          ? t("花名册人员", "roster person")
          : t("名称匹配", "nickname mapping")}
      </h2>
      {#if tab === "roster"}{#if editing >= 0}<label>
            ID<input value={form.personId} readonly />
          </label>{/if}<label>
          {t("姓名", "Canonical name")} *<input
            value={form.canonicalName}
            oninput={updateCanonicalName}
          />
        </label><label>
          {t("拼音", "Pinyin")}<input
            bind:value={form.pinyin}
            oninput={(event) => { autoPinyin = !event.currentTarget.value.trim(); }}
            placeholder={t("留空自动生成", "Auto-generated when blank")}
          />
        </label><div class="group-field">
          {t("分组代码", "Group code")}<GroupPicker label={t("分组代码", "Group code")} {groups} {language} bind:value={form.group} onCreate={createGroup}
            onSelect={() => { rosterGroupPicked = true; error = ""; }} />
        </div><label class="check">
          <input type="checkbox" bind:checked={form.active} />
          {t("启用", "Active")}
        </label>{:else}<label>
          {t("昵称", "Nickname")} *<input bind:value={form.zoomName} />
        </label><label>
          {t("对应人员", "Roster person")} *<RosterPicker
            {roster}
            {language}
            value={form.personId || undefined}
            includeInactive
            disabled={saving || deleting}
            placeholder={t("搜索姓名、拼音或编号", "Search names, pinyin, or ID")}
            onSelect={(id) => { form.personId = id; }}
            onClear={() => { form.personId = ""; }}
          />
        </label><label>
          {t("备注", "Notes")}<textarea bind:value={form.notes}></textarea>
        </label>{/if}{#if error}<p class="error" role="alert">{error}</p>{/if}<FormActions
        submitLabel={t("保存", "Save")}
        cancelLabel={t("取消", "Cancel")}
        onSubmit={submit}
        onCancel={() => (form = null)}
        busy={saving}
        busyLabel={t("保存中…", "Saving…")}
      />{#if editing >= 0}<button class="danger" disabled={deleting} onclick={() => remove(form)}>
          {deleting ? t("删除中…", "Deleting…") : t("删除", "Delete")}
        </button>{/if}
    </section>
  </div>{/if}
{#if bulkOpen}<div class="overlay">
    <section class="slide-panel">
      <h2>{t("批量编辑", "Bulk edit")} · {tab === "roster" ? bulkDraft.ids.length : selected.length}</h2>
      {#if tab === "roster"}<div class="group-field">
          {t("分组代码", "Group code")}<GroupPicker label={t("分组代码", "Group code")} {groups} {language} bind:value={bulkGroup} keepCurrent onCreate={createGroup} onSelect={() => error = ""} />
        </div><label>
          {t("启用状态", "Active status")}<select bind:value={bulkActive}>
            <option value="">{t("保持不变", "Keep unchanged")}</option><option
              value="true"
            >
              {t("启用", "Active")}
            </option><option value="false">{t("停用", "Inactive")}</option>
          </select>
        </label>{:else}<label>
          {t(
            "花名册人员 ID（留空保持不变）",
            "Roster person ID (blank keeps current)",
          )}<select bind:value={bulkPerson}>
            <option value="">
              {t("保持不变", "Keep unchanged")}
            </option>{#each roster as p}<option value={p.personId}>
                {p.personId} · {p.canonicalName}
              </option>{/each}
          </select>
        </label><label>
          {t("备注（留空保持不变）", "Notes (blank keeps current)")}<input
            bind:value={bulkNotes}
          />
        </label>{/if}{#if error}<p class="error" role="alert">{error}</p>{/if}<FormActions
        submitLabel={t("应用", "Apply")}
        cancelLabel={t("取消", "Cancel")}
        onSubmit={applyBulk}
        onCancel={() => (bulkOpen = false)}
        disabled={tab === "roster" && !bulkDraft.ids.length}
        busy={bulkSaving}
        busyLabel={t("应用中…", "Applying…")}
      />
    </section>
  </div>{/if}
<ImportWorkflowPanel
  open={!preview && pasteOpen}
  title={`${t("导入", "Import")} · ${tab === "roster" ? t("花名册", "Roster") : t("名称匹配", "Name Matching")}`}
  closeLabel={t("关闭", "Close")}
  onClose={() => (pasteOpen = false)}
>
  <p>
    {t(
      "选择 CSV 文件，或粘贴 CSV 内容。请先预览变更再确认导入。",
      "Choose a CSV file or paste CSV content. Preview changes before confirming the import.",
    )}
  </p>
  <p class="import-help">{#if tab === "roster"}{t("支持表头：id、canonicalName/姓名、pinyin/拼音、group/分组、active/启用、delete/删除。更新时可选列留空表示保持原值；新增必须有姓名；delete 需要 id 并会级联删除昵称。", "Supported headers: id, canonicalName/姓名, pinyin/拼音, group/分组, active/启用, delete/删除. Blank optional cells keep current values on update; adds need a name; delete requires id and removes linked aliases.")}{:else}{t("支持表头：id、canonicalName/姓名、nickname/昵称、delete/删除、lastUsed/最后使用时间。新增或更新需要昵称及 id 或姓名；delete 需要 id。", "Supported headers: id, canonicalName/姓名, nickname/昵称, delete/删除, lastUsed/最后使用时间. Adds and updates need a nickname and either id or canonical name; delete requires id.")}{/if}</p>
  <button onclick={() => file?.click()}>
    {t("选择 CSV 文件", "Choose CSV file")}
  </button><textarea
    bind:value={importText}
    oninput={() => (importBytes = null)}
    placeholder={t("或在此粘贴 CSV 内容…", "Or paste CSV content here…")}
  ></textarea>
  <div class="actions">
    <button class="primary" onclick={previewImport}>
      {t("生成预览", "Preview")}
    </button><button
      onclick={() => {
        importText = "";
        importBytes = null;
      }}
    >
      {t("清除", "Clear")}
    </button><button
      onclick={() => {
        importText = "";
        importBytes = null;
        pasteOpen = false;
      }}
    >
      {t("取消", "Cancel")}
    </button>
  </div>
</ImportWorkflowPanel>
{#if preview}<div class="overlay">
    <section class="slide-panel import-panel">
      <h2 bind:this={previewHeading} tabindex="-1">{t("导入预览", "Import preview")}</h2>
      <ImportPreviewSummary {changes} {t} />
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              {#each [["row", "行", "Row"], ["action", "操作", "Action"], ["id", "编号", "ID"], ["before", "导入前", "Before"], ["after", "导入后", "After"], ["notes", "说明", "Notes"], ["aliasImpact", "关联昵称", "Alias impact"]] as [key, zh, en]}<th>
                  {t(zh, en)}
                </th>{/each}
            </tr>
          </thead><tbody>
            {#each changes as c}<tr class:rejected={["reject", "rejected"].includes(String(c.action || c.status).toLowerCase()) || c.rejected === true}>
                <td>{c.row}</td><td>{importActionLabel(c.action)}</td><td>{c.id}</td><td>
                  {#each fields(c.before) as [key, value]}{@render previewField(key, value)}{/each}
                </td><td>{#each fields(c.after, c.action === "update" || c.action === "updated" ? c.before : null) as [key, value]}{@render previewField(key, value)}{/each}</td><td>{c.notes || c.reason}</td><td>
                  {c.aliasImpact || 0}
                </td>
              </tr>{:else}<tr><td colspan="100" class="empty-changes">{t("此文件没有变更", "No changes in this file")}</td></tr>{/each}
          </tbody>
        </table>
      </div>
      {#if error}<p class="error">{error}</p>{/if}
      <div class="actions">
        <button class="primary" onclick={commitImport} disabled={!applicableCount}>
          {t(`确认导入 ${applicableCount} 条`, `Commit ${applicableCount} changes`)}
        </button><button onclick={() => (preview = null)}>
          {t("返回", "Back")}
        </button>
      </div>
    </section>
  </div>{/if}

{#snippet previewField(key: string, value: unknown)}
  <div><b>{importFieldLabel(key, t)}:</b> {#if key === "group"}<GroupCode code={value} {groups} {language} />{:else}{display(value)}{/if}</div>
{/snippet}

<style>
  .group-field { display: grid; gap: 6px; margin: 15px 0; font-size: 12px; color: #555e6b; }
  .rejected { background: #fff0f0; color: #8a1c1c; }
  .import-help { color: #596273; font-size: 12px; line-height: 1.5; }
  .config-workspace {
    padding: 18px;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
  }
  .actions {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .count-pill {
    padding: 7px 13px;
    border-radius: 20px;
    background: #f1f3f7;
    color: #516078;
    font-size: 12px;
    font-weight: 650;
    white-space: nowrap;
  }
  .toolbar {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 10px 0;
  }
  .sort {
    border: 0;
    background: transparent;
    color: inherit;
    padding: 0;
    cursor: pointer;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.04em;
  }
  .col-filter {
    display: block;
    width: 100%;
    min-width: 60px;
    margin-top: 8px;
    border: 1px solid #e2e5ea;
    border-radius: 6px;
    padding: 7px;
    font-size: 11px;
  }
  .table-wrap {
    max-height: calc(100vh - 330px);
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  .table-wrap table {
    width: 100%;
    min-width: 760px;
    border-collapse: collapse;
    font-size: 13px;
  }
  .table-wrap th {
    position: sticky;
    top: 0;
    z-index: 2;
    padding: 11px 14px;
    background: #f3f4f7;
    color: #42516a;
    text-align: left;
  }
  .table-wrap th input {
    font-weight: 400;
  }
  .table-wrap td {
    height: 52px;
    padding: 10px 14px;
    border-top: 1px solid #e1e5ed;
  }
  .data-row {
    cursor: pointer;
  }
  .data-row:hover {
    background: #f7f9fc;
  }
  .status-dot {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #138447;
  }
  .status-dot.inactive {
    background: #aeb5c0;
  }
  .overlay {
    position: fixed;
    inset: 0;
    background: #17203366;
    display: flex;
    justify-content: flex-end;
    z-index: 5;
  }
  .slide-panel {
    height: 100%;
    width: min(440px, 95vw);
    overflow: auto;
    background: white;
    padding: 28px;
    box-shadow: -8px 0 28px #17203322;
  }
  .slide-panel h2 {
    font-size: 18px;
    margin: 12px 0 22px;
  }
  .slide-panel label {
    display: grid;
    gap: 6px;
    margin: 15px 0;
    font-size: 12px;
    color: #555e6b;
  }
  .slide-panel input:not([type="checkbox"]),
  .slide-panel textarea {
    width: 100%;
    padding: 10px;
    border: 1px solid #dce0e7;
    border-radius: 7px;
  }
  .slide-panel label.check {
    display: flex;
    align-items: center;
  }
  .close {
    float: right;
    border: 0;
    background: transparent;
    font-size: 24px;
  }
  .danger {
    color: #b83333;
  }
  .error {
    color: #b42318;
  }
  .empty-changes{padding:18px;text-align:center;color:var(--muted);font-size:11px}
</style>
