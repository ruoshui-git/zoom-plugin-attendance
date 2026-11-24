<script lang="ts">
  import { meeting } from "../../lib/stores";
  import { t } from "../../lib/ui";
  import WindowControls from "../../lib/common/WindowControls.svelte";
  import LivePage from "../LivePage.svelte";
</script>
<main class="compact live-compact">
  {#if $meeting}<LivePage compact />{:else}<div class="bar"><b>{t("实时出勤", "Live attendance")}</b><WindowControls inCompact /></div><p class="empty">{t("未在会议中", "Not in a meeting")}</p>{/if}
</main>
<style>
  /* The page scrolls (one scrollbar); a 100vh scroll box here would be multiplied by the UI-size zoom. */
  .compact { box-sizing:border-box; width:100%; min-width:0; padding:0 8px 8px; background:var(--canvas); color:var(--text); font-size:12px; overflow-x:clip; }
  .bar {display:flex;align-items:center;justify-content:space-between;min-height:30px}.empty{text-align:center;color:var(--muted);font-size:12px}
</style>
