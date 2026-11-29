// Chart helpers shared by the views that draw with uPlot.

/** A design token resolved to a colour canvas understands (tokens use light-dark()). */
export function colour(name: string, alpha = 1): string {
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  probe.style.display = "none";
  document.body.append(probe);
  const rgb = getComputedStyle(probe).color;
  probe.remove();
  const m = rgb.match(/\d+(\.\d+)?/g);
  if (!m || m.length < 3) return rgb || "#888";
  // Keep the token's own alpha (separators are translucent) and apply ours on top.
  const own = m[3] === undefined ? 1 : Number(m[3]);
  return `rgba(${m[0]}, ${m[1]}, ${m[2]}, ${own * alpha})`;
}
