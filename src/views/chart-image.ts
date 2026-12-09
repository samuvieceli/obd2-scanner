// Charts: one picture with every visible chart stacked, each with its
// title, for "Save as PNG" and "Copy".
import uPlot from "uplot";
import { cssVar } from "../theme";

export interface ChartPicture {
  title: string;
  canvas: HTMLCanvasElement;
}

/** Draws the charts one under the other on a new canvas, in the theme colors. */
export function stackCharts(canvases: ChartPicture[]): HTMLCanvasElement {
  const scale = uPlot.pxRatio;
  const titleH = Math.round(28 * scale);
  const padding = Math.round(8 * scale);
  const w = Math.max(...canvases.map((c) => c.canvas.width));
  const hgt = canvases.reduce((a, c) => a + c.canvas.height + titleH, 0) + 2 * padding;
  const out = document.createElement("canvas");
  out.width = w;
  out.height = hgt;
  const ctx = out.getContext("2d")!;
  ctx.fillStyle = cssVar("--surface") || "#111827";
  ctx.fillRect(0, 0, w, hgt);
  ctx.font = `${14 * scale}px system-ui, sans-serif`;
  let y = padding;
  for (const c of canvases) {
    ctx.fillStyle = cssVar("--text") || "#fff";
    ctx.fillText(c.title, 12 * scale, y + 18 * scale);
    y += titleH;
    ctx.drawImage(c.canvas, 0, y);
    y += c.canvas.height;
  }
  return out;
}
