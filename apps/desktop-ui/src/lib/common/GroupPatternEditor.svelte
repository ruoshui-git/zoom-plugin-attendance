<script lang="ts">
  import GroupCode from "./GroupCode.svelte";
  import GroupPicker from "./GroupPicker.svelte";
  import type { RosterGroup } from "../models";

  export let values: string[];
  export let groups: readonly RosterGroup[];
  export let language = "en";
  export let label: string;
  export let placeholder = "";
  export let reorder = false;

  let dragging: number | null = null;
  const t = (zh: string, en: string) => language.startsWith("zh") ? zh : en;
  function move(from: number, to: number) {
    if (from === to || to < 0 || to >= values.length) return;
    const next = [...values];
    const [token] = next.splice(from, 1);
    next.splice(to, 0, token);
    values = next;
  }
  function startDrag(event: DragEvent, index: number) {
    if (!reorder) return;
    dragging = index;
    event.dataTransfer?.setData("text/plain", values[index]);
    if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
  }
  function drop(event: DragEvent, to: number) {
    if (dragging === null) return;
    event.preventDefault();
    move(dragging, to);
    dragging = null;
  }
</script>

<fieldset>
  <legend>{label}</legend>
  <ul>
    {#each values as token, index}
      <li class:reorder draggable={reorder} ondragstart={(event) => startDrag(event, index)}
        ondragover={(event) => { if (dragging !== null) event.preventDefault(); }}
        ondrop={(event) => drop(event, index)} ondragend={() => dragging = null}>
        {#if reorder}<span aria-hidden="true" class="grip">⋮⋮</span>{/if}
        <GroupCode code={token} {groups} {language} pattern />
        {#if reorder}
          <button type="button" disabled={index === 0} aria-label={t(`上移 ${token}`, `Move ${token} up`)} onclick={() => move(index, index - 1)}>↑</button>
          <button type="button" disabled={index === values.length - 1} aria-label={t(`下移 ${token}`, `Move ${token} down`)} onclick={() => move(index, index + 1)}>↓</button>
        {/if}
        <button type="button" aria-label={t(`移除 ${token}`, `Remove ${token}`)} onclick={() => values = values.filter((_, i) => i !== index)}>×</button>
      </li>
    {/each}
  </ul>
  <GroupPicker {groups} {language} label={t(`添加${label}`, `Add ${label.toLowerCase()}`)} {placeholder} pattern
    onPick={(codes) => { values = [...values, ...codes]; }} />
</fieldset>

<style>
  fieldset { min-width: 0; padding: 0; border: 0; margin: 10px 0; }
  legend { font-size: 12px; font-weight: 650; padding: 0; margin-bottom: 4px; }
  ul { list-style: none; padding: 0; margin: 0; display: flex; flex-wrap: wrap; gap: 5px; }
  ul:not(:empty) { margin-bottom: 6px; }
  li { display: inline-flex; align-items: center; gap: 3px; border: 1px solid var(--line); border-radius: 999px; padding: 2px 4px 2px 7px; overflow-wrap: anywhere; }
  li button { min-height: 22px; min-width: 22px; padding: 0 3px; border: 0; background: transparent; }
  .grip { cursor: grab; color: var(--muted); }
</style>
