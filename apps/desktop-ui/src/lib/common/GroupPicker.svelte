<script lang="ts">
  import { onDestroy, tick } from "svelte";
  import { compareGroupCodes, groupCodeIssue, groupDisplay, groupIdentity, matchesGroupSearch, trimGroupCode } from "../group-label";
  import { codeIssueText, parseGroupPatterns } from "../group-management";
  import { toCssPx } from "../css-zoom";
  import Tooltip from "./Tooltip.svelte";
  import type { RosterGroup } from "../models";

  export let groups: readonly RosterGroup[] = [];
  export let language = "en";
  export let label: string;
  export let value: string | null = "";
  export let keepCurrent = false;
  export let pattern = false;
  export let placeholder = "";
  export let onPick: (codes: string[]) => void = () => {};
  export let onSelect: () => void = () => {};
  export let onCreate: (code: string) => Promise<void> = async () => {};

  let host: HTMLDivElement;
  let anchor: HTMLButtonElement;
  let input: HTMLInputElement;
  let popup: HTMLDivElement;
  let open = false;
  let query = "";
  let saving = false;
  let interaction = 0;
  let error = "";
  let position = "";
  let issue: ReturnType<typeof groupCodeIssue>;
  const t = (zh: string, en: string) => language.startsWith("zh") ? zh : en;

  $: display = groupDisplay(value, groups, language);
  $: current = value === null ? t("保持不变", "Keep current") : display.label;
  $: options = [...groups].filter((group) => (!pattern || !group.code.includes("*"))
    && matchesGroupSearch(group.code, groups, query, language))
    .sort((a, b) => compareGroupCodes(a.code, b.code));
  $: code = trimGroupCode(query);
  $: exists = groups.some((group) => groupIdentity(group.code) === code);
  $: issue = pattern ? parseGroupPatterns(query, groups).issue : groupCodeIssue(query, groups);

  function place() {
    const rect = anchor.getBoundingClientRect();
    const width = Math.min(Math.max(toCssPx(rect.width), 250), toCssPx(window.innerWidth) - 16);
    const below = toCssPx(window.innerHeight - rect.bottom) - 8;
    const above = toCssPx(rect.top) - 8;
    const flip = below < 76 && above > below;
    const edge = flip ? `bottom:${toCssPx(window.innerHeight - rect.top) + 4}px` : `top:${toCssPx(rect.bottom) + 4}px`;
    const left = Math.max(8, Math.min(toCssPx(rect.left), toCssPx(window.innerWidth) - width - 8));
    position = `${edge};left:${left}px;width:${width}px;max-height:${Math.min(310, Math.max(0, flip ? above : below))}px`;
  }
  async function show() {
    if (open) { close(); return; }
    open = true;
    error = "";
    query = "";
    place();
    await tick();
    input?.focus();
  }
  function close(focus = false) {
    interaction++;
    saving = false;
    open = false;
    if (focus) anchor?.focus();
  }
  onDestroy(() => interaction++);
  function select(next: string | null) {
    if (pattern && next !== null) onPick([next]);
    else { value = next; onSelect(); }
    close(true);
  }
  function addPatterns(text: string) {
    const result = parseGroupPatterns(text, groups);
    if (result.issue) { error = codeIssueText(result.issue, t); return; }
    if (result.values.length) { onPick(result.values); close(true); }
  }
  async function add() {
    if (!code || saving) return;
    if (pattern) { addPatterns(query); return; }
    if (exists) { select(code); return; }
    if (issue) return;
    const submitted = code;
    const request = interaction;
    saving = true;
    try {
      await onCreate(submitted);
      if (request === interaction) select(submitted);
    } catch (cause) {
      if (request === interaction) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (request === interaction) saving = false;
    }
  }
  function focusOption(option?: HTMLButtonElement) {
    if (!option) return;
    option.focus({ preventScroll: true });
    option.scrollIntoView({ block: "nearest" });
  }
  function keys(event: KeyboardEvent) {
    if (!open) return;
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close(true); }
    const buttons = Array.from(popup?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") || []);
    if (event.target === input && event.key === "Enter" && !event.isComposing) {
      event.preventDefault();
      if (code && (exists || (!issue && !options.length))) void add();
      else focusOption(buttons[0]);
    }
    const index = buttons.findIndex((button) => button === event.target);
    if ((event.target === input || index >= 0) && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      const next = index < 0 ? (event.key === "ArrowDown" ? 0 : buttons.length - 1)
        : index + (event.key === "ArrowDown" ? 1 : -1);
      if (buttons[next]) focusOption(buttons[next]);
      else {
        input.focus({ preventScroll: true });
        input.scrollIntoView({ block: "nearest" });
      }
    }
  }
  function paste(event: ClipboardEvent) {
    const text = event.clipboardData?.getData("text") || "";
    if (pattern && /[,\n]/u.test(text)) { event.preventDefault(); addPatterns(text); }
  }
</script>

<svelte:window onpointerdown={(event) => { if (open && !host.contains(event.target as Node)) close(); }}
  onresize={() => { if (open) place(); }} />
<svelte:document onscrollcapture={(event) => { if (open && event.target !== popup) place(); }} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="picker" role="group" aria-label={label} bind:this={host} onkeydown={keys}
  onfocusout={(event) => { if (open && event.relatedTarget && !host.contains(event.relatedTarget as Node)) close(); }}>
  <Tooltip text={!open && !pattern && value !== null ? display.name : ""}>
    <button type="button" class="trigger" bind:this={anchor} onclick={show} aria-expanded={open} aria-label={pattern ? label : `${label}, ${current}`}>
      {pattern ? label : current}<span aria-hidden="true">▾</span>
    </button>
  </Tooltip>
  {#if open}
    <div class="popup" style={position} bind:this={popup}>
      <input bind:this={input} bind:value={query} oninput={() => error = ""} onpaste={paste}
        aria-label={label} placeholder={pattern ? placeholder.replace(/\n/g, ", ") : t("搜索代码或名称", "Search code or name")} />
      {#if !pattern}
        {#if keepCurrent && !code}<button type="button" onclick={() => select(null)}>{t("保持不变", "Keep current")}</button>{/if}
        {#if matchesGroupSearch("", groups, query, language)}<button type="button" onclick={() => select("")}>{t("未分组", "Ungrouped")}</button>{/if}
      {/if}
      {#each options as option (option.code)}
        <button type="button" onclick={() => select(groupIdentity(option.code))}>
          {groupIdentity(option.code)}{option.name ? ` — ${option.name}` : ""}
        </button>
      {/each}
      {#if error}<p role="alert">{error}</p>
      {:else if code && issue && !exists}<p role="alert">{codeIssueText(issue, t)}</p>
      {:else if code && !exists}
        <button type="button" disabled={saving} onclick={add}>{pattern ? t(`添加“${code}”`, `Add “${code}”`) : t(`创建分组“${code}”`, `Create group “${code}”`)}</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .trigger { display: flex; justify-content: space-between; width: 100%; text-align: left; gap: 8px; }
  .picker > :global(.tip) { display: flex; width: 100%; }
  .popup { position: fixed; z-index: 1050; display: grid; gap: 4px; box-sizing: border-box; overflow: auto; background: var(--surface); border: 1px solid var(--line); border-radius: 8px; padding: 6px; box-shadow: 0 8px 24px #18253b30; }
  .popup input { min-width: 0; width: 100%; }
  .popup button { display: block; text-align: left; white-space: normal; overflow-wrap: anywhere; }
  .popup button:focus { background: var(--accent-soft); border-color: var(--accent); }
  .popup p { margin: 4px; color: #b42318; }
</style>
