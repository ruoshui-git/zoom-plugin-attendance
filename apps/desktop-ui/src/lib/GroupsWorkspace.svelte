<script lang="ts">
  import { tick } from "svelte";
  import {
    GroupApiError, commitRosterGroupsCsv, deleteRosterGroup, loadConfig, previewRosterGroupsCsv,
    renameRosterGroup, rosterGroupsCsvExportUrl, saveRosterGroups,
    type GroupCsvPreview, type GroupCsvSource, type GroupRevisions,
  } from "./api";
  import GroupCode from "./common/GroupCode.svelte";
  import ImportPreviewSummary from "./common/ImportPreviewSummary.svelte";
  import SlideOverPanel from "./common/SlideOverPanel.svelte";
  import { compareGroupCodes, groupCodeIssue, groupHasLegacyCode, groupIdentity, groupNameValid, matchesGroupSearch, trimGroupCode } from "./group-label";
  import { codeIssueText, groupImpact, groupUsage } from "./group-management";
  import type { MeetingProfile, RosterGroup } from "./models";
  import { toast } from "./toast";

  export let groups: RosterGroup[] = [];
  export let roster: { group?: string; active?: boolean }[] = [];
  export let profiles: MeetingProfile[] = [];
  export let revisions: GroupRevisions;
  export let language = "en";
  export let exportLanguage = "en";

  type Review = {
    from: string;
    to?: string;
    name?: string;
    revisions: GroupRevisions;
    impact: ReturnType<typeof groupImpact>;
  };
  let panel: "edit" | "review" | "csv" | "preview" | null = null;
  let search = "";
  let original: RosterGroup | null = null;
  let draft = { code: "", name: "" };
  let review: Review | null = null;
  let csv = "";
  let file: { name: string; bytes: number[] } | null = null;
  let preview: { source: GroupCsvSource; result: GroupCsvPreview } | null = null;
  let busy = false;
  let notice = "";
  let error = "";
  const t = (zh: string, en: string) => language.startsWith("zh") ? zh : en;

  $: visible = groups.filter((group) => matchesGroupSearch(group.code, groups, search, language))
    .sort((a, b) => compareGroupCodes(a.code, b.code));
  $: usage = groupUsage(roster, profiles);
  $: applicable = preview?.result.changes.filter((change) => change.action !== "Reject").length ?? 0;
  $: blockers = review?.to === undefined ? review?.impact.affected.filter((item) => item.blocksDelete) ?? [] : [];
  $: title = panel === "edit" ? (original ? t("编辑分组", "Edit group") : t("添加分组", "Add group"))
    : panel === "review" ? (review?.to === undefined ? t("删除分组", "Delete group") : t("更改分组代码", "Change group code"))
    : panel === "csv" ? t("导入分组", "Import groups") : t("分组导入预览", "Groups import preview");

  function close() {
    if (busy) return;
    panel = null;
    error = notice = "";
  }
  function edit(group: RosterGroup | null) {
    original = group;
    draft = { code: group?.code ?? "", name: group?.name ?? "" };
    error = notice = "";
    panel = "edit";
  }
  function reviewChange(from: string, to?: string, name?: string) {
    review = { from, to, name, revisions: { ...revisions }, impact: groupImpact(from, roster, profiles, to) };
    error = "";
    panel = "review";
  }
  function blockerMessage(ids: string[]) {
    const names = ids.map((id) => profiles.find((profile) => profile.id === id)?.name || id).join(", ");
    return t(`请先更改以下考勤配置，否则删除会将其适用范围扩大到所有分组：${names}。`,
      `Change these attendance profiles first. Deleting the group would expand their scope to all groups: ${names}.`);
  }
  async function handleError(cause: unknown) {
    if (cause instanceof GroupApiError) {
      if (cause.data.error === "stale_revision") {
        await loadConfig();
        await tick();
        notice = t("配置已刷新。请重新查看并确认更改。", "Configuration reloaded. Review and confirm the changes again.");
        if (panel === "review" && review) {
          if (!groups.some((group) => groupIdentity(group.code) === review?.from)) {
            panel = null;
            toast.warning(t("此分组已不存在。", "This group no longer exists."));
          } else if (review.to === undefined) reviewChange(review.from);
          else panel = "edit";
        } else if (panel === "preview" && preview) {
          const source = preview.source;
          preview = null;
          panel = "csv";
          const result = await previewRosterGroupsCsv(source).catch((reason) => {
            error = reason instanceof Error ? reason.message : String(reason);
            return null;
          });
          if (result) {
            preview = { source, result };
            panel = "preview";
          }
        }
        return;
      }
      if (cause.data.error === "would_widen_profile" && "profiles" in cause.data) {
        error = blockerMessage(cause.data.profiles);
        return;
      }
      if (cause.data.error === "code_conflict") {
        error = codeIssueText("conflict", t);
        if (panel === "review" && review?.to !== undefined) panel = "edit";
        return;
      }
    }
    error = cause instanceof Error ? cause.message : String(cause);
  }
  async function save() {
    error = "";
    const from = original && groupIdentity(original.code);
    const to = trimGroupCode(draft.code);
    const codeChanged = from === null || to !== from || (draft.code !== original?.code && draft.code !== to);
    if (codeChanged) {
      error = codeIssueText(groupCodeIssue(draft.code, groups, from ?? undefined), t);
      if (error) return;
    }
    const nameChanged = draft.name !== original?.name;
    if (nameChanged && !groupNameValid(draft.name)) {
      error = t("分组名称最多 80 个字符，不得包含换行或控制字符。", "Group name can have up to 80 characters and cannot contain line breaks or control characters.");
      return;
    }
    const name = trimGroupCode(draft.name);
    const current = groups.find((group) => groupIdentity(group.code) === from);
    if (original && !current) {
      error = t("此分组已不存在。", "This group no longer exists.");
      return;
    }
    if (from !== null && from !== to) {
      reviewChange(from, to, nameChanged ? name : undefined);
      return;
    }
    if (!nameChanged && original) { close(); return; }
    busy = true;
    try {
      await saveRosterGroups(current ? groups.map((group) => group === current ? { ...group, name } : group) : [...groups, { code: to, name }], revisions.groups);
      panel = null;
      toast.success(t("分组已保存。", "Group saved."));
    } catch (cause) { await handleError(cause); }
    finally { busy = false; }
  }
  async function applyReview() {
    if (!review || blockers.length || busy) return;
    const { from, to, name, revisions: expectedRevisions } = review;
    error = "";
    busy = true;
    try {
      if (to === undefined) await deleteRosterGroup({ code: from, expectedRevisions });
      else await renameRosterGroup({ from, to, name, expectedRevisions });
      panel = null;
      toast.success(to === undefined ? t("分组已删除。", "Group deleted.") : t("分组代码已更改。", "Group code changed."));
    } catch (cause) { await handleError(cause); }
    finally { busy = false; }
  }
  function startImport() {
    csv = "";
    file = preview = null;
    error = notice = "";
    panel = "csv";
  }
  async function readFile(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const selected = input.files?.[0];
    input.value = "";
    if (!selected) return;
    busy = true;
    try { file = { name: selected.name, bytes: Array.from(new Uint8Array(await selected.arrayBuffer())) }; }
    catch (cause) { await handleError(cause); }
    finally { busy = false; }
  }
  async function previewImport() {
    const source: GroupCsvSource = file ? { csvBytes: file.bytes } : { csv };
    error = notice = "";
    busy = true;
    try {
      preview = { source, result: await previewRosterGroupsCsv(source) };
      panel = "preview";
    } catch (cause) { await handleError(cause); }
    finally { busy = false; }
  }
  async function commitImport() {
    if (!preview || !applicable || busy) return;
    error = "";
    busy = true;
    try {
      await commitRosterGroupsCsv({ ...preview.source, expectedRevisions: preview.result.expectedRevisions });
      panel = null;
      toast.success(t("分组已导入。", "Groups imported."));
    } catch (cause) { await handleError(cause); }
    finally { busy = false; }
  }
</script>

<section class="panel">
  <div class="panel-title">
    <h2>{t("分组", "Groups")}</h2>
    <div class="actions">
      <button class="primary" onclick={() => edit(null)}><span aria-hidden="true">＋</span> {t("添加分组", "Add group")}</button>
      <button onclick={startImport}>{t("导入 CSV", "Import CSV")}</button>
      <a class="export-button" href={rosterGroupsCsvExportUrl(exportLanguage)} download>{t("导出 CSV", "Export CSV")}</a>
      <span class="count-pill">{groups.length} {t("条记录", "records")}</span>
    </div>
  </div>
  <div class="toolbar">
    <input type="search" bind:value={search} aria-label={t("搜索分组", "Search groups")} placeholder={t("搜索代码或名称", "Search code or name")} />
  </div>
  <div class="table-wrap">
    <table>
      <thead><tr>
        <th>{t("分组代码", "Group code")}</th><th>{t("分组名称", "Group name")}</th>
        <th>{t("成员", "Members")}</th><th>{t("考勤配置", "Profiles")}</th><th>{t("操作", "Actions")}</th>
      </tr></thead>
      <tbody>
        {#each visible as group (group.code)}
          {@const code = groupIdentity(group.code)}
          {@const counts = usage.get(code)}
          <tr>
            <td><GroupCode {code} {groups} {language} />{#if groupHasLegacyCode(group, groups)}<small class="error">{t("代码无效，请重命名", "Invalid code — rename it")}</small>{/if}</td>
            <td>{group.name || "—"}</td>
            <td>{counts?.inactive ? `${counts.total} (${counts.inactive} ${t("停用", "inactive")})` : counts?.total ?? 0}</td>
            <td>{counts?.profiles ?? 0}</td>
            <td><div class="actions">
              <button aria-label={t(`编辑 ${code}`, `Edit ${code}`)} onclick={() => edit(group)}>{t("编辑", "Edit")}</button>
              <button class="danger" aria-label={t(`删除 ${code}`, `Delete ${code}`)} onclick={() => { notice = ""; reviewChange(code); }}>{t("删除", "Delete")}</button>
            </div></td>
          </tr>
        {:else}<tr><td colspan="5">{t("没有匹配的分组。", "No matching groups.")}</td></tr>{/each}
      </tbody>
    </table>
  </div>
</section>

<SlideOverPanel open={panel !== null} {title} closeLabel={t("关闭", "Close")} onClose={close}>
  {#if notice}<p role="status">{notice}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if panel === "edit"}
    <form onsubmit={(event) => { event.preventDefault(); if (!busy) void save(); }}>
      <label>{t("分组代码", "Group code")}<input bind:value={draft.code} /></label>
      <label>{t("分组名称", "Group name")}<input bind:value={draft.name} /></label>
      <div class="actions">
        <button type="submit" class="primary" disabled={busy}>{t("保存", "Save")}</button>
        <button type="button" onclick={close} disabled={busy}>{t("取消", "Cancel")}</button>
      </div>
    </form>
  {:else if panel === "review" && review}
    <p><GroupCode code={review.from} {groups} {language} /> → <GroupCode code={review.to} {groups} {language} /></p>
    {#if review.name !== undefined}<p>{t("分组名称", "Group name")} · {review.name || "—"}</p>{/if}
    <p>{t(`受影响的成员 ${review.impact.total} 位（${review.impact.inactive} 位停用）`, `Members affected · ${review.impact.total} (${review.impact.inactive} inactive)`)}</p>
    <p>{t("历史记录也会显示此更改", "Past records show the change too")}</p>
    {#each review.impact.affected as item (item.profile.id)}
      <div class="profile-impact"><strong>{item.profile.name || item.profile.id}</strong>
        <ul>
          {#if item.scope}<li>{t("纳入分组中的精确代码", "Exact code in included groups")}</li>{/if}
          {#if item.sort}<li>{t("分组排序中的精确代码", "Exact code in group sort order")}</li>{/if}
          {#each item.losses as loss}
            <li>{loss.field === "includedSubgroups" ? t("纳入分组", "Included groups") : t("分组排序", "Group sort order")} ·
              <GroupCode code={loss.token} {groups} {language} pattern chip /> {t("将不再匹配", "will no longer match")}</li>
          {/each}
        </ul>
      </div>
    {/each}
    {#if blockers.length}<p class="error" role="alert">{blockerMessage(blockers.map((item) => item.profile.id))}</p>{/if}
    <div class="actions">
      <button class:danger={review.to === undefined} class:primary={review.to !== undefined} disabled={busy || !!blockers.length} onclick={applyReview}>
        {review.to === undefined ? t("确认删除", "Confirm delete") : t("确认更改", "Confirm change")}
      </button>
      <button disabled={busy} onclick={() => { if (review?.to !== undefined) { error = ""; panel = "edit"; } else close(); }}>
        {review.to === undefined ? t("取消", "Cancel") : t("返回", "Back")}
      </button>
    </div>
  {:else if panel === "csv"}
    <p>{t("选择 CSV 文件或粘贴 CSV。表头：分组代码、分组名称、删除（可选）。空名称保留现有名称。", "Choose a CSV file or paste CSV. Headers are code, name, and optional delete. A blank name keeps the current name.")}</p>
    <label>{t("CSV 文件", "CSV file")}<input type="file" accept=".csv,text/csv" onchange={readFile} disabled={busy} /></label>
    {#if file}<p>{file.name} <button onclick={() => file = null} disabled={busy}>{t("移除文件", "Remove file")}</button></p>
    {:else}<label>{t("CSV 内容", "CSV content")}<textarea bind:value={csv} rows="7"></textarea></label>{/if}
    <button class="primary" disabled={busy || (!csv.trim() && !file)} onclick={previewImport}>{t("生成预览", "Preview")}</button>
  {:else if panel === "preview" && preview}
    <ImportPreviewSummary changes={preview.result.changes} {t} />
    {#if preview.result.changes.some((change) => change.action === "Delete")}<p>{t("删除会将成员移至未分组。历史记录也会显示此更改", "Deleting groups moves their members to Ungrouped. Past records show the change too")}</p>{/if}
    <div class="table-wrap"><table>
      <thead><tr><th>{t("行", "Row")}</th><th>{t("操作", "Action")}</th><th>{t("分组代码", "Group code")}</th>
        <th>{t("导入前的名称", "Previous name")}</th><th>{t("导入后的名称", "New name")}</th><th>{t("说明", "Notes")}</th></tr></thead>
      <tbody>{#each preview.result.changes as change}
        {@const impact = change.action === "Delete" ? change.impact : undefined}
        {@const displayedGroup = change.after ?? change.before}
        <tr class:rejected={change.action === "Reject"}><td>{change.row}</td>
          <td>{t(({Add:"新增", Update:"更新", Delete:"删除", Reject:"拒绝"})[change.action], change.action)}</td>
          <td><GroupCode code={change.code} groups={displayedGroup ? [displayedGroup] : []} {language} /></td>
          <td>{change.before?.name || "—"}</td><td>{change.after?.name || "—"}</td><td>
            {change.notes}
            {#if impact}
              <div>{t(`受影响的成员 ${impact.total} 位（${impact.inactive} 位停用）`, `Members affected · ${impact.total} (${impact.inactive} inactive)`)}</div>
              <div>{t(`受影响的考勤配置 ${impact.affected.length} 个`, `Profiles affected · ${impact.affected.length}`)}</div>
              {#each impact.affected as item}
                <div>{item.name || item.id}
                  {#if item.scope} · {t("纳入分组", "Included groups")}{/if}
                  {#if item.sort} · {t("分组排序", "Group sort order")}{/if}
                  {#each item.losses as loss}
                    <div>{loss.field === "includedSubgroups" ? t("纳入分组", "Included groups") : t("分组排序", "Group sort order")} ·
                      <GroupCode code={loss.token} groups={preview.result.value} {language} pattern chip /> {t("将不再匹配", "will no longer match")}</div>
                  {/each}
                </div>
              {/each}
            {/if}
          </td>
        </tr>
      {/each}</tbody>
    </table></div>
    <div class="actions">
      <button class="primary" disabled={!applicable || busy} onclick={commitImport}>{t(`确认导入 ${applicable} 条`, `Commit ${applicable} ${applicable === 1 ? "change" : "changes"}`)}</button>
      <button disabled={busy} onclick={() => { panel = "csv"; error = notice = ""; }}>{t("返回", "Back")}</button>
    </div>
  {/if}
</SlideOverPanel>

<style>
  section.panel { padding: 18px; min-width: 0; }
  .panel-title { flex-wrap: wrap; }
  .toolbar { padding: 10px 0; }
  .count-pill { padding: 7px 13px; border-radius: 20px; background: #f1f3f7; color: #516078; font-size: 12px; font-weight: 650; white-space: nowrap; }
  .export-button { display: inline-flex; align-items: center; min-height: 30px; padding: 6px 10px; border: 1px solid var(--line-strong); border-radius: var(--radius-sm); background: var(--surface); color: #3d3d56; font-size: 12px; line-height: 1.35; text-decoration: none; transition: background .15s, border-color .15s; }
  .export-button:hover { border-color: #aab9d0; background: #f8faff; }
  .export-button:focus-visible { outline: 3px solid #2866df35; outline-offset: 1px; }
  .table-wrap { overflow: auto; border: 1px solid var(--line); border-radius: 8px; }
  table { width: 100%; border-collapse: collapse; }
  th, td { padding: 8px; text-align: left; border-bottom: 1px solid var(--line); overflow-wrap: anywhere; }
  th { background: var(--surface); }
  tbody tr:last-child td { border-bottom: 0; }
  small, label { display: grid; gap: 4px; margin: 6px 0; }
  .error { color: #b42318; }
  .rejected { background: #fff0f0; }
  .profile-impact { margin: 12px 0; }
  .profile-impact ul { margin: 4px 0; }
  .table-wrap + .actions { margin-top: 12px; }
  textarea { width: 100%; }
</style>
