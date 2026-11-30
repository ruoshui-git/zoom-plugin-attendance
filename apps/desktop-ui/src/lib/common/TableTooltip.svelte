<script lang="ts">
  import { onDestroy } from "svelte";
  import { toCssPx } from "../css-zoom";
  export let targetTable: HTMLTableElement | null = null;
  let content = "", x = 0, y = 0, timer: ReturnType<typeof setTimeout> | undefined;
  function hide() { if (timer) clearTimeout(timer); timer = undefined; content = ""; }
  function enter(event: MouseEvent) {
    const cell = (event.target as HTMLElement | null)?.closest("td, th") as HTMLElement | null;
    hide();
    // Cells can clip inside an inner `.cell-clip` element (e.g. the capped sticky name).
    const clip = cell?.querySelector<HTMLElement>(".cell-clip");
    if (!cell || (cell.scrollWidth <= cell.clientWidth && !(clip && clip.scrollWidth > clip.clientWidth))) return;
    const text = cell.innerText || cell.textContent || "";
    if (!text.trim()) return;
    timer = setTimeout(() => { content = text; x = Math.min(toCssPx(event.clientX) + 12, toCssPx(window.innerWidth) - 340); y = Math.min(toCssPx(event.clientY) + 14, toCssPx(window.innerHeight) - 80); timer = undefined; }, 500);
  }
  function move(event: MouseEvent) { if (content) { x = Math.min(toCssPx(event.clientX) + 12, toCssPx(window.innerWidth) - 340); y = Math.min(toCssPx(event.clientY) + 14, toCssPx(window.innerHeight) - 80); } }
  function leave(event: MouseEvent) { if (!(event.relatedTarget as HTMLElement | null)?.closest("td, th")) hide(); }
  // Re-attach when the table element changes; always detach on destroy.
  let attached: HTMLTableElement | null = null;
  function detach() { attached?.removeEventListener("mouseenter", enter, true); attached?.removeEventListener("mousemove", move, true); attached?.removeEventListener("mouseleave", leave, true); attached = null; }
  $: if (targetTable !== attached) { detach(); hide(); if (targetTable) { targetTable.addEventListener("mouseenter", enter, true); targetTable.addEventListener("mousemove", move, true); targetTable.addEventListener("mouseleave", leave, true); attached = targetTable; } }
  onDestroy(() => { detach(); hide(); });
</script>
{#if content}<div class="table-tooltip" style={`left:${Math.max(8,x)}px;top:${Math.max(8,y)}px`}>{content}</div>{/if}
<style>.table-tooltip{position:fixed;z-index:9999;max-width:min(520px,calc(100vw - 16px));padding:6px 10px;border-radius:6px;background:#202938;color:white;font-size:12px;white-space:pre-wrap;overflow-wrap:anywhere;pointer-events:none;box-shadow:0 4px 16px #0003}</style>
