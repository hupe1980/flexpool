import type uPlot from "uplot";
// Chart helpers shared by the views that draw with uPlot.

/**
 * A design token resolved to a colour canvas understands (tokens use light-dark()), with `alpha`
 * applied on top of the token's own: the browser mixes it, so no colour is written here.
 */
export function colour(name: string, alpha = 1): string {
  const probe = document.createElement("span");
  probe.style.color =
    alpha === 1 ? `var(${name})` : `color-mix(in srgb, var(${name}) ${alpha * 100}%, transparent)`;
  probe.style.display = "none";
  document.body.append(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  return resolved;
}

/** uPlot plugin: vertical lines for the now instant and each gate, drawn behind the series. */
export function markers(now: () => number | undefined, gates: () => number[]): uPlot.Plugin {
  return {
    hooks: {
      drawAxes: [
        (u) => {
          const ctx = u.ctx;
          const { top, height } = u.bbox;
          const line = (x: number, stroke: string, dash: number[], width: number) => {
            const px = u.valToPos(x, "x", true);
            if (px < u.bbox.left || px > u.bbox.left + u.bbox.width) return;
            ctx.save();
            ctx.strokeStyle = stroke;
            ctx.setLineDash(dash);
            ctx.lineWidth = width * devicePixelRatio;
            ctx.beginPath();
            ctx.moveTo(px, top);
            ctx.lineTo(px, top + height);
            ctx.stroke();
            ctx.restore();
          };
          for (const g of gates()) line(g, colour("--gate-line"), [4, 4], 1);
          const n = now();
          if (n !== undefined) line(n, colour("--now-line"), [], 2);
        },
      ],
    },
  };
}
