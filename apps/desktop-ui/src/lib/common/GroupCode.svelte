<script lang="ts">
  import Tooltip from "./Tooltip.svelte";
  import { compareGroupCodes, groupDisplay, groupIdentity, groupPatternMatches } from "../group-label";
  import type { RosterGroup } from "../models";

  export let code: unknown;
  export let groups: readonly RosterGroup[] = [];
  export let language = "en";
  export let pattern = false;
  export let chip = false;

  $: display = groupDisplay(code, groups, language);
  $: wildcard = pattern && typeof code === "string" && code.includes("*");
  $: label = pattern && typeof code === "string" && code ? code : display.label;
  $: matches = wildcard ? groups.map((group) => groupIdentity(group.code))
    .filter((group) => group && groupPatternMatches(String(code), group)).sort(compareGroupCodes) : [];
  $: hint = wildcard ? (matches.join(", ") || (language.startsWith("zh") ? "没有匹配的分组" : "No matching groups")) : display.name;
</script>

{#if hint}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <Tooltip text={hint}><span class:chip tabindex="0">{label}</span></Tooltip>
{:else}
  <span class:chip>{label}</span>
{/if}

<style>
  .chip { display: inline-block; border: 1px solid color-mix(in srgb,var(--accent) 42%,white); border-radius: 999px; background: var(--accent-soft); color: var(--accent); font-size: 12px; padding: 4px 10px; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
