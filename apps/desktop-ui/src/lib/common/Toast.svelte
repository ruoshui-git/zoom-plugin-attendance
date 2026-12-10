<script lang="ts">
  import { fade } from "svelte/transition";
  import { toast } from "../toast";
  import { t } from "../ui";
  import Tooltip from "./Tooltip.svelte";
  import type { ToastMessage, ToastType } from "./toast-types";
  let { toasts = [], onDismiss }: { toasts: ToastMessage[]; onDismiss: (id: string) => void } = $props();
  let progress = $state(new Map<string, number>());
  // One 50ms ticker while any toast is shown (as in AttendFlow). It must not depend on `toasts` itself:
  // the store emits every 50ms, and restarting the interval on each emit meant it never fired (bar stuck at 100%).
  const hasToasts = $derived(toasts.length > 0);
  $effect(() => {
    if (!hasToasts) { progress = new Map(); return; }
    const timer = setInterval(() => { progress = new Map(toasts.filter((item) => item.duration > 0).map((item) => [item.id, toast.getProgress(item.id)])); }, 50);
    return () => clearInterval(timer);
  });
  const icons: Record<ToastType, string> = { success: "✓", error: "✕", warning: "⚠", info: "ℹ" };
</script>

<div class="toast-container" aria-live="polite">
  {#each toasts as item (item.id)}
    <div class="toast toast-{item.type}" role="status" out:fade={{ duration: 200 }} onmouseenter={() => toast.pause(item.id)} onmouseleave={() => toast.resume(item.id)}>
      <span class="toast-icon" aria-hidden="true">{icons[item.type]}</span>
      <div class="toast-message">
        {item.message}
        {#if item.link}
          <a class="toast-link" href={item.link.href} target="_blank" rel="noopener noreferrer">{item.link.label}</a>
        {/if}
      </div>
      <Tooltip text={t("关闭", "Close")}><button type="button" class="toast-dismiss" onclick={() => onDismiss(item.id)} aria-label={t("关闭", "Close")}>✕</button></Tooltip>
      {#if item.duration > 0}<div class="toast-progress"><div class="toast-progress-bar" class:paused={item.paused} style="width: {progress.get(item.id) ?? 100}%"></div></div>{/if}
    </div>
  {/each}
</div>

<style>
  .toast-container{position:fixed;top:1rem;right:1rem;z-index:9999;display:flex;flex-direction:column;gap:.5rem;width:min(24rem,calc(100% - 2rem));pointer-events:none}
  .toast{position:relative;display:flex;align-items:flex-start;gap:.75rem;padding:.875rem 1rem 1rem;border:1px solid var(--line);border-left:4px solid var(--accent);border-radius:var(--radius-md);background:var(--surface);color:var(--text);box-shadow:0 4px 12px #0002;pointer-events:auto;animation:toast-in .2s ease-out;overflow-wrap:anywhere}
  .toast-success{border-left-color:var(--success)}.toast-error{border-left-color:var(--danger)}.toast-warning{border-left-color:var(--warning)}.toast-info{border-left-color:var(--accent)}
  .toast-icon{flex:none;width:1.25rem;font-size:1rem;font-weight:700;text-align:center;color:var(--accent)}.toast-success .toast-icon{color:var(--success)}.toast-error .toast-icon{color:var(--danger)}.toast-warning .toast-icon{color:var(--warning)}
  .toast-message{flex:1;min-width:0;font-size:max(12px,var(--font-body));line-height:1.45;white-space:pre-wrap;color:var(--text)}
  .toast-link{display:block;width:fit-content;color:var(--accent);text-decoration:underline}
  .toast-dismiss{flex:none;width:1.75rem;min-height:1.75rem;margin:-.25rem -.25rem 0 0;padding:0;border:0;background:transparent;color:var(--muted);font-size:1rem}.toast-dismiss:hover{background:var(--surface-soft);color:var(--text)}
  .toast-progress{position:absolute;bottom:0;left:0;right:0;height:3px;background:var(--line);border-radius:0 0 calc(var(--radius-md) - 1px) max(0px,calc(var(--radius-md) - 4px));overflow:hidden}.toast-progress-bar{height:100%;background:currentColor;transition:width .05s linear}.toast-progress-bar.paused{transition:none}.toast-success .toast-progress-bar{color:var(--success)}.toast-error .toast-progress-bar{color:var(--danger)}.toast-warning .toast-progress-bar{color:var(--warning)}.toast-info .toast-progress-bar{color:var(--accent)}
  @keyframes toast-in{from{transform:translateX(30%);opacity:0}to{transform:translateX(0);opacity:1}}
  /* Small windows (compact live view): slim toasts along the bottom edge instead of a tall stack over the content. */
  @media(max-width:480px),(max-height:360px){.toast-container{top:auto;bottom:.4rem;left:.4rem;right:.4rem;width:auto;gap:.3rem}.toast{padding:.35rem .5rem .5rem;gap:.4rem;border-left-width:3px}.toast-message{font-size:11px;line-height:1.3}.toast-icon{font-size:.8rem;width:.9rem}.toast-dismiss{width:1.3rem;min-height:1.3rem;font-size:.8rem}}
  @media(prefers-reduced-motion:reduce){.toast{animation:none}.toast-progress-bar{transition:none}}
</style>
