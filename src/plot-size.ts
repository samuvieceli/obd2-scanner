import uPlot from "uplot";

/** Mount in the card's content area. uPlot manages the canvas's device pixel ratio. */
export function responsivePlot(
  slot: HTMLElement,
  options: Omit<uPlot.Options, "width">,
  data: uPlot.AlignedData,
): uPlot {
  // Round down so a fractional CSS width never clips the last pixel.
  const width = () => Math.floor(slot.getBoundingClientRect().width);
  const observer = new ResizeObserver(() => {
    const available = width();
    // Mini mode hides the main UI. Keep the last useful size while hidden.
    if (available > 0 && available !== plot.width) {
      plot.setSize({ width: available, height: options.height });
    }
  });
  const plot = new uPlot({
    ...options,
    width: width() || 320,
    hooks: {
      ...options.hooks,
      destroy: [() => observer.disconnect(), ...(options.hooks?.destroy ?? [])],
    },
  }, data, slot);
  observer.observe(slot);
  return plot;
}
