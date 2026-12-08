import type uPlot from "uplot";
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
