<script lang="ts">
  import { tick } from "svelte";
  import { groupIdentity } from "../group-label";
  import GroupCode from "./GroupCode.svelte";
  import GroupPicker from "./GroupPicker.svelte";
  import type { RosterGroup } from "../models";

  export let values: string[];
  export let groups: readonly RosterGroup[];
  export let language = "en";
  export let label: string;
  export let placeholder = "";
  export let reorder = false;
  export let onSelectionsChange: (tokens: string[]) => void = () => {};

  let dragging: number | null = null;
  let nextId = 0;
  let chips: { id: number; token: string; selectedCode: boolean }[] = [];
  $: reconcile(values);
  const t = (zh: string, en: string) => language.startsWith("zh") ? zh : en;
  function newChip(token: string, selectedCode = false) { return { id: nextId++, token, selectedCode }; }
  function reconcile(tokens: string[]) {
    const available = new Map<string, typeof chips>();
    for (const chip of chips) {
      if (!available.has(chip.token)) available.set(chip.token, []);
      available.get(chip.token)!.push(chip);
    }
    chips = tokens.map((token) => available.get(token)?.shift() ?? newChip(token));
  }
  function update(next: typeof chips) {
    chips = next;
    values = next.map((chip) => chip.token);
    onSelectionsChange(next.filter((chip) => chip.selectedCode).map((chip) => chip.token));
  }
  function add(codes: string[]) {
    const available = new Set(groups.map((entry) => groupIdentity(entry.code)));
    update([...chips, ...codes.map((code) => newChip(code, !code.includes("*") && available.has(code)))]);
  }
  async function move(from: number, to: number, control?: HTMLButtonElement) {
    if (from === to || to < 0 || to >= chips.length) return;
    const next = [...chips];
    const [chip] = next.splice(from, 1);
    next.splice(to, 0, chip);
    const item = control?.closest("li");
    update(next);
    if (item && control === item.ownerDocument.activeElement) {
      await tick();
      (control.disabled ? item.querySelector<HTMLButtonElement>("[data-move]:not(:disabled)") : control)?.focus();
    }
  }
  function startDrag(event: DragEvent, index: number) {
    if (!reorder) return;
    dragging = chips[index].id;
    event.dataTransfer?.setData("text/plain", chips[index].token);
    if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
  }
  function drop(event: DragEvent, to: number) {
    if (dragging === null) return;
    event.preventDefault();
    const from = chips.findIndex((chip) => chip.id === dragging);
    if (from >= 0) void move(from, to);
    dragging = null;
  }
</script>

<fieldset>
  <legend>{label}</legend>
  <ul>
    {#each chips as { id, token }, index (id)}
      <li class:reorder draggable={reorder} ondragstart={(event) => startDrag(event, index)}
        ondragover={(event) => { if (dragging !== null) event.preventDefault(); }}
        ondrop={(event) => drop(event, index)} ondragend={() => dragging = null}>
        {#if reorder}<span aria-hidden="true" class="grip">⋮⋮</span>{/if}
        <GroupCode code={token} {groups} {language} pattern />
        {#if reorder}
          <button type="button" data-move disabled={index === 0} aria-label={t(`上移 ${token}`, `Move ${token} up`)} onclick={(event) => move(index, index - 1, event.currentTarget)}>↑</button>
          <button type="button" data-move disabled={index === chips.length - 1} aria-label={t(`下移 ${token}`, `Move ${token} down`)} onclick={(event) => move(index, index + 1, event.currentTarget)}>↓</button>
        {/if}
        <button type="button" aria-label={t(`移除 ${token}`, `Remove ${token}`)} onclick={() => update(chips.filter((chip) => chip.id !== id))}>×</button>
      </li>
    {/each}
  </ul>
  <GroupPicker {groups} {language} label={t(`添加${label}`, `Add ${label.toLowerCase()}`)} {placeholder} pattern
    onPick={add} />
</fieldset>

<style>
  fieldset { min-width: 0; padding: 0; border: 0; margin: 10px 0; }
  legend { font-size: 12px; font-weight: 650; padding: 0; margin-bottom: 4px; }
  ul { list-style: none; padding: 0; margin: 0; display: flex; flex-wrap: wrap; gap: 5px; }
  ul:not(:empty) { margin-bottom: 6px; }
  li { display: inline-flex; align-items: center; gap: 4px; min-height: 27px; padding: 2px 4px 2px 10px; border: 1px solid color-mix(in srgb,var(--accent) 42%,white); border-radius: 999px; background: var(--accent-soft); color: var(--accent); font-size: 12px; overflow-wrap: anywhere; }
  li button { min-height: 22px; min-width: 22px; padding: 0 3px; border: 0; background: transparent; color: inherit; }
  .grip { cursor: grab; color: var(--muted); font-size: 10px; line-height: 1; }
</style>
