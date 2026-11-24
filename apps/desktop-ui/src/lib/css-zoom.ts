export function rootZoom(): number {
  const raw = document.documentElement.style.zoom || getComputedStyle(document.documentElement).zoom;
  const zoom = Number.parseFloat(raw);
  return Number.isFinite(zoom) && zoom > 0 ? zoom : 1;
}

export function toCssPx(viewportPx: number): number {
  return viewportPx / rootZoom();
}
