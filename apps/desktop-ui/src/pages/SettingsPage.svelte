<script lang="ts">
  import appIcon from "../assets/app-icon.png";
  import { tick } from "svelte";
  import { SPONSOR_LINKS } from "../lib/sponsor-links";
  import {
    meeting,
    record,
    recordEvents,
    stateValue,
    configs,
    language,
    mode,
    page,
    recordCounts,
    recordModes,
    meetings,
    settings,
    zoom,
    connected,
    selectedRecords,
    configTab,
    recordImportPreview,
    stateRevision,
    configRevision,
    stagedState,
    uiScale,
    UI_SCALE_STEPS,
  } from "../lib/stores";
  import {
    get,
    refresh,
    reloadGroupConfiguration,
    loadConfig,
    saveConfig,
    saveSettings,
    download,
    downloadBackup,
    exportRecords,
    exportOne,
    exportAll,
    deleteRecords,
    previewRecordImport,
    commitRecordImport,
    loadExampleDataQuiet,
    addConfig,
    editConfig,
    removeConfig,
    loadState,
    loadRecordEvents,
    currentUsers,
    saveRecordState,
    captureManual,
    captureHands,
    applyOverrides,
    saveDecision,
    selectProfile,
    profileGuess,
    resetOverrides,
    switchMode,
    zoomSignIn,
    zoomSignOut,
    zoomAction,
    chooseLanguage,
  } from "../lib/api";
  import { t, dateTime, timeOnly } from "../lib/ui";
  import { getLiveStatusLabel } from "../lib/session-labels";
  import { formatMinutes } from "../lib/formatting";
  import { zoomSidebarLabel, zoomSignedIn } from "../lib/zoom-status";
  import ToggleSwitch from "../lib/common/ToggleSwitch.svelte";
  import { confirmDialog } from "../lib/ui";
  import { toast } from "../lib/toast";
  import { getScrollDelta } from "../lib/ui-scale-scroll";
  import { busyKeys, runBusy } from "../lib/busy";
  $: backupBusy = $busyKeys.has("settings-backup");
  $: exampleBusy = $busyKeys.has("settings-example");
  $: restoreBusy = $busyKeys.has("settings-restore");
  $: presetBusy = $busyKeys.has("settings-preset");
  $: clearBusy = $busyKeys.has("settings-clear");
  $: zoomBusy = $busyKeys.has("settings-zoom");
  $: settingsBusy = $busyKeys.has("settings-save");
  async function saveSettingsBusy(){ await runBusy("settings-save", saveSettings); }

  let fileInput: HTMLInputElement;
  let presetInput: HTMLInputElement;
  let restorePreview: any = null;
  const presetEndpoint = "/api/import/attendflow-backup";
  const presetSections = [
    ["roster", "花名册", "Roster"],
    ["aliases", "名称匹配", "Name matching"],
    ["profiles", "考勤配置", "Attendance profiles"],
    ["groups", "分组", "Groups"],
  ] as const;
  type PresetPreview = {
    current: Record<string, number>;
    incoming: Record<string, number>;
    revisions: Record<string, number>;
  };
  let presetPreview: { name: string; data: Record<string, unknown>; summary: PresetPreview } | null = null;
  function clearRecordView(){record.set({rows:[],summary:{}});recordEvents.set([]);stateValue.set({mode:'generic'});stateRevision.set(0);}
  const scaleLabels = [
    ["紧凑", "Compact"], ["中等", "Medium"], ["大号", "Large"],
    ["超大", "Extra Large"], ["特大", "Maximum"],
  ];
  let pendingIndex: number | null = null;
  $: uiScaleIndex = Math.max(0, UI_SCALE_STEPS.indexOf($uiScale));
  $: displayedScaleIndex = pendingIndex ?? uiScaleIndex;
  function trackUiScale(event: Event) {
    pendingIndex = Number((event.currentTarget as HTMLInputElement).value);
  }
  function getScrollContainer(element: HTMLElement): HTMLElement | Element {
    const main = element.closest("main");
    if (
      main &&
      ["auto", "scroll"].includes(getComputedStyle(main).overflowY) &&
      main.scrollHeight > main.clientHeight
    ) return main;
    return document.scrollingElement ?? document.documentElement;
  }
  async function changeUiScale(event: Event) {
    const index = Number((event.currentTarget as HTMLInputElement).value);
    const scale = UI_SCALE_STEPS[index];
    if (!scale) return;
    const previousScale = $uiScale;
    const slider = event.currentTarget as HTMLInputElement;
    const previousTop = slider.getBoundingClientRect().top;
    const scrollContainer = getScrollContainer(slider);
    uiScale.set(scale);
    pendingIndex = null;
    const [zh, en] = scaleLabels[index];
    if (scale !== previousScale) {
      toast.success(t(`设置端界面字号已设为${zh}。`, `Settings panel UI size set to ${en}.`));
    }
    await tick();
    requestAnimationFrame(() => {
      const currentTop = slider.getBoundingClientRect().top;
      const delta = getScrollDelta(previousTop, currentTop);
      if (scrollContainer === document.scrollingElement || scrollContainer === document.documentElement) {
        window.scrollBy(0, delta);
      } else {
        (scrollContainer as HTMLElement).scrollTop += delta;
      }
    });
  }
  async function restoreBackup(event: Event) {
    const input=event.currentTarget as HTMLInputElement; const file=input.files?.[0]; if(!file)return;
    presetPreview = null;
    restorePreview=null;
    try {
      const data=JSON.parse(await file.text());
      const response=await fetch('/api/backup/preview',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(data)});
      const preview=await response.json();
      if(!response.ok || preview.errors?.length) throw Error(preview.errors?.join('; ') || preview.message || preview.error || 'Preview failed');
      restorePreview=data; restorePreview.summary=preview;
    } catch(error:any){toast.error(error.message)} finally {input.value=''}
  }
  async function commitRestore(){
    if(!restorePreview)return;
    if(!await confirmDialog({title:t('恢复完整备份','Restore Full Backup'),message:t('这将用备份完整替换当前本地数据，包括考勤记录、花名册、名称匹配、考勤配置和设置。此操作无法撤销。','This fully replaces current local data with the backup, including records, roster, name matching, profiles, and settings. This cannot be undone.'),destructive:true}))return;
    await runBusy("settings-restore", async () => { const r=await fetch('/api/backup',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(restorePreview)});const d=await r.json().catch(()=>({}));
    if(r.ok){restorePreview=null;$meeting=null;clearRecordView();await Promise.all([loadConfig(),refresh()]);if(d.cleanupErrors?.length)toast.warning(t('部分本地文件无法删除，请关闭占用这些文件的程序后重试。','Some local files could not be deleted. Close any program using them and try again.'));toast.success(t(`完整备份已恢复。考勤记录 ${d.records} 条，花名册 ${d.roster} 条，名称匹配 ${d.aliases} 条，考勤配置 ${d.profiles} 条。`,`Backup restored. Records: ${d.records}, roster: ${d.roster}, matching: ${d.aliases}, profiles: ${d.profiles}.`))}
    else toast.error(r.status===409?t('会议端当前仍在记录考勤，请结束后再恢复备份。','Meeting panel is still capturing attendance. End the attendance record before restoring a full backup.'):d.message||d.error||'Restore failed'); });
  }
  async function previewPreset(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    await runBusy("settings-preset", async () => {
      presetPreview = null;
      restorePreview = null;
      try {
        const fileData = JSON.parse(await file.text());
        // Send only configuration, including when a full backup was selected.
        const { version, schemaVersion, rosterPeople, aliasMappings, attendanceProfiles, rosterGroups, settings } = fileData;
        const data = { version, schemaVersion, rosterPeople, aliasMappings, attendanceProfiles, rosterGroups, settings };
        const response = await fetch(`${presetEndpoint}/preview`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(data),
        });
        const summary = await response.json().catch(() => ({}));
        if (!response.ok) throw Error(summary.message || t("无法预览此预设。", "Could not preview this preset."));
        presetPreview = { name: file.name, data, summary };
      } catch (error) {
        toast.error(error instanceof Error ? error.message : t("无法读取此预设。", "Could not read this preset."));
      }
    });
  }
  async function importPreset() {
    const preview = presetPreview;
    if (!preview) return;
    await runBusy("settings-preset", async () => {
      try {
        const response = await fetch(presetEndpoint, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ ...preview.data, expectedRevisions: preview.summary.revisions }),
        });
        if (response.status === 409) {
          presetPreview = null;
          throw Error(t("预览后配置已更改，请重新选择预设文件。", "Configuration changed after preview. Select the preset file again."));
        }
        if (!response.ok) {
          const error = await response.json().catch(() => ({}));
          throw Error(error.message || t("无法导入此预设。", "Could not import this preset."));
        }
        presetPreview = null;
        await reloadGroupConfiguration();
        toast.success(t("配置预设已导入。", "Configuration preset imported."));
      } catch (error) {
        toast.error(error instanceof Error ? error.message : t("无法导入此预设。", "Could not import this preset."));
      }
    });
  }
  async function clearLocalRecords(){if(!await confirmDialog({title:t('清空本地数据','Clear Local Data'),message:t('确定要清空当前设备上的所有本地数据吗？这会删除考勤记录、花名册、名称匹配、考勤配置和同步状态，并恢复为全新空白状态。此操作无法撤销。','Are you sure you want to clear all local data on this device? This deletes attendance records, roster, Zoom name matching, attendance profiles, and sync state, then resets the app to a blank slate. This cannot be undone.'),destructive:true}))return;await runBusy("settings-clear", async()=>{const r=await fetch('/api/local-data',{method:'DELETE'});const d=await r.json().catch(()=>({}));if(r.ok){$meeting=null;clearRecordView();await Promise.all([loadConfig(),refresh()]);if(d.cleanupErrors?.length)toast.warning(t('部分本地文件无法删除，请关闭占用这些文件的程序后重试。','Some local files could not be deleted. Close any program using them and try again.'));toast.success(t(`本地数据已清空。考勤记录 ${d.records} 条，花名册 ${d.roster} 条，名称匹配 ${d.aliases} 条，考勤配置 ${d.profiles} 条已重置。`,`Local data cleared. Reset ${d.records} attendance records, ${d.roster} roster entries, ${d.aliases} matching rows, and ${d.profiles} attendance profiles.`))}else toast.error(r.status===409?t('会议端当前仍在记录考勤，请结束后再清空本地数据。','Meeting panel is still capturing attendance. End the attendance record before clearing local data.'):d.message||d.error||'Clear failed')})}
  async function exportBackup(){ await runBusy("settings-backup", downloadBackup); }
  async function loadExamples(){ await runBusy("settings-example", async()=>{try{await loadExampleDataQuiet()}catch(e:any){toast.error(`${t('写入示例数据失败：','Failed to add example data: ')}${e.message}`)}}); }
  async function signOut() {
    await runBusy("settings-zoom", async () => {
      if (await zoomSignOut()) zoom.set(await get("/api/zoom").catch(() => null));
    });
  }
  async function signIn(){ await runBusy("settings-zoom", zoomSignIn); }
</script>

<section class="panel settings">
  <h2>{t("语言与界面", "Language and display")}</h2>
  <p>
    {t(
      "界面语言与导出语言分别设置。",
      "Set the interface and export language separately.",
    )}
  </p>
  <div class="language-options">
    <button
      class:chosen={$language === "zh-CN"}
      aria-pressed={$language === "zh-CN"}
      onclick={() => chooseLanguage("zh-CN")}
    >
      简体中文
    </button><button
      class:chosen={$language === "en"}
      aria-pressed={$language === "en"}
      onclick={() => chooseLanguage("en")}
    >
      English
    </button>
  </div>
  <label>
    {t("导出语言", "Export language")}
    <select bind:value={$settings.exportLanguage} onchange={saveSettingsBusy} disabled={settingsBusy}>
      <option value="en">English</option><option value="zh">简体中文</option>
    </select>
  </label><div class="ui-scale-control">
    <div class="ui-scale-heading"><span>{t("大小", "UI size")}</span><b>{t(scaleLabels[displayedScaleIndex][0], scaleLabels[displayedScaleIndex][1])}</b></div>
    <div class="ui-scale-ends" aria-hidden="true"><span>A-</span><span>A+</span></div>
    <input class="ui-scale-slider" type="range" min="0" max="4" step="1" value={displayedScaleIndex} aria-label={t("设置端界面字号", "Settings panel UI size")} oninput={trackUiScale} onchange={changeUiScale} />
    <div class="ui-scale-ticks" aria-hidden="true">{#each UI_SCALE_STEPS as scale, index}<span class:active={index <= displayedScaleIndex}></span>{/each}</div>
  </div><div class="settings-toggle"><ToggleSwitch label={t("默认折叠筛选器", "Collapse filters by default")} bind:checked={$settings.filterDefaultsClosed} onChange={saveSettingsBusy}/></div>
  <div class="zoom-account">
    <div>
      <b>{t("Zoom 账号", "Zoom account")}</b>
      <p>{zoomSidebarLabel($zoom, $connected, t)}</p>
    </div>
    {#if zoomSignedIn($zoom)}<button class="danger" onclick={signOut} disabled={zoomBusy}>
        {zoomBusy ? t("处理中…", "Working…") : t("退出 Zoom 登录", "Sign out of Zoom")}
      </button>{:else if $zoom?.state !== "not_configured"}<button
        class="primary"
        onclick={signIn}
        disabled={zoomBusy}
      >
        {zoomBusy ? t("登录中…", "Signing in…") : t("使用 Zoom 登录", "Sign in with Zoom")}
      </button>{/if}
  </div>
  <div class="settings-actions">
    <button onclick={loadExamples} disabled={exampleBusy || presetBusy}>
      {exampleBusy ? t("写入中…", "Loading…") : t("导入示例数据", "Load example data")}
    </button><button onclick={exportBackup} disabled={backupBusy}>
      {backupBusy ? t("导出中…", "Exporting…") : t("导出完整备份", "Export full backup")}
    </button><button disabled={presetBusy || exampleBusy || restoreBusy || clearBusy} onclick={() => presetInput.click()}>
      {t("导入配置预设", "Import Configuration Preset")}
    </button><button disabled={!!$meeting || restoreBusy || presetBusy} title={$meeting ? t('会议端当前仍在记录考勤，请结束后再恢复备份。','Meeting panel is still capturing attendance. End the attendance record before restoring a full backup.') : ''} onclick={() => fileInput.click()}>
      {t("恢复完整备份", "Restore Full Backup")}
    </button><button
      class="danger"
      disabled={!!$meeting || clearBusy || presetBusy}
      title={$meeting ? t('会议端当前仍在记录考勤，请结束后再清空本地数据。','Meeting panel is still capturing attendance. End the attendance record before clearing local data.') : ''}
      onclick={clearLocalRecords}
    >
      {clearBusy ? t("清空中…", "Clearing…") : t("清空本地数据", "Clear Local Data")}
    </button><input
      bind:this={fileInput}
      type="file"
      accept="application/json,.json"
      hidden
      onchange={restoreBackup}
    />
    <input
      bind:this={presetInput}
      type="file"
      accept="application/json,.json"
      aria-label={t("配置预设文件", "Configuration preset file")}
      hidden
      onchange={previewPreset}
    />
  </div>
  {#if presetPreview}
    <div class="restore-preview">
      <h3>{t("配置预览", "Configuration preview")}</h3>
      <p>{presetPreview.name}</p>
      <p>{t("导入将替换下列配置，并保留已有考勤记录。", "Import replaces the configuration below and keeps existing attendance records.")}</p>
      <table>
        <thead>
          <tr><th>{t("数据区域", "Data Area")}</th><th>{t("当前本地", "Current Local")}</th><th>{t("预设内容", "Preset Content")}</th></tr>
        </thead>
        <tbody>
          {#each presetSections as [key, zh, en]}
            <tr><th scope="row">{t(zh, en)}</th><td>{presetPreview.summary.current[key]}</td><td>{presetPreview.summary.incoming[key]}</td></tr>
          {/each}
        </tbody>
      </table>
      {#if presetPreview.summary.revisions.settings !== undefined}
        <p>{t("此文件也将替换本地应用设置。", "This file also replaces local app settings.")}</p>
      {/if}
      <div class="actions">
        <button class="primary" onclick={importPreset} disabled={presetBusy || exampleBusy || restoreBusy || clearBusy}>
          {presetBusy ? t("导入中…", "Importing…") : t("应用预设", "Apply Preset")}
        </button>
        <button onclick={() => presetPreview = null} disabled={presetBusy}>{t("取消", "Cancel")}</button>
      </div>
    </div>
  {/if}
  {#if restorePreview}
    <div class="restore-preview"><h3>{t('备份预览','Backup preview')}</h3>
      <p>{t('备份版本','Backup Version')}: {restorePreview.summary.version}　{t('备份时间','Backed Up At')}: {restorePreview.summary.exportedAt}</p>
      <table><thead><tr><th>{t('数据区域','Data Area')}</th><th>{t('当前本地','Current Local')}</th><th>{t('备份内容','Backup Content')}</th><th>{t('内容说明','What This Contains')}</th></tr></thead><tbody>
        {#each [['records','考勤记录','Attendance records'],['roster','花名册','Roster'],['aliases','名称匹配','Name matching'],['profiles','考勤配置','Attendance profiles'],['groups','分组','Groups']] as row}
          <tr><td>{t(row[1],row[2])}</td><td>{restorePreview.summary.current[row[0]]}</td><td>{restorePreview.summary.backup[row[0]]}</td><td>{t('将被完整替换','Replaced by backup content')}</td></tr>
        {/each}
      </tbody></table><button class="danger" onclick={commitRestore} disabled={restoreBusy}>{restoreBusy ? t('恢复中…','Restoring…') : t('恢复','Restore')}</button><button onclick={()=>restorePreview=null} disabled={restoreBusy}>{t('取消','Cancel')}</button>
    </div>
  {/if}
  <div class="about">
    <img class="mark" src={appIcon} alt="" width="28" height="28" />
    <div>
      <b>{t("出勤助手桌面版", "AttendFlow Desktop")}</b><small>
        Zoom Companion · {t(
          "仅本地保存考勤记录",
          "Local-only attendance records",
        )}
      </small>
      {#if SPONSOR_LINKS.kofi || SPONSOR_LINKS.githubSponsors}
        <div class="sponsor-links">
          {#if SPONSOR_LINKS.kofi}
            <a href={SPONSOR_LINKS.kofi} target="_blank" rel="noopener noreferrer">{t("通过 Ko-fi 赞助", "Support on Ko-fi")}</a>
          {/if}
          {#if SPONSOR_LINKS.githubSponsors}
            <a href={SPONSOR_LINKS.githubSponsors} target="_blank" rel="noopener noreferrer">{t("通过 GitHub Sponsors 赞助", "Sponsor on GitHub")}</a>
          {/if}
        </div>
      {/if}
    </div>
  </div>
</section>
<style>
  .ui-scale-control{max-width:420px;margin:16px 0 10px;color:#596273;font-size:12px}
  .ui-scale-heading,.ui-scale-ends{display:flex;justify-content:space-between;align-items:center}
  .ui-scale-heading b{color:var(--text);font-weight:600}
  .ui-scale-ends{margin:12px 2px 0;color:#7d8490;font-weight:650}
  .ui-scale-slider{display:block;width:100%;accent-color:var(--accent);padding:0!important;min-height:20px!important}
  .ui-scale-ticks{display:flex;justify-content:space-between;padding:0 6px;margin-top:-2px}
  .ui-scale-ticks span{width:5px;height:5px;border-radius:50%;background:var(--line-strong)}
  .ui-scale-ticks span.active{background:var(--accent)}
  .sponsor-links{display:flex;flex-wrap:wrap;gap:4px 14px;margin-top:8px;font-size:11px}
  .sponsor-links a{color:var(--accent)}
</style>
