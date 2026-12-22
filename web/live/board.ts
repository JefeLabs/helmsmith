// The throughput page's data: the page's half of what `examples/bare/live/data.rs` does for the native view.

/** One update: a row, its new value, and the line's next point. Both in hundredths. */
export type Tick = [row: number, value: number, line: number];

export type Row = { value: number; change: number; updates: number };

export const LINE_POINTS = 2000;

/** Takes batches as they come and gives all of them to `draw` in the next frame: one redraw for a frame at most. */
export function onePerFrame<T>(ask: (frame: () => void) => void, draw: (batches: T[]) => void): (batch: T) => void {
  let waiting: T[] = [];
  return (batch) => {
    waiting.push(batch);
    if (waiting.length > 1) return;
    ask(() => {
      const batches = waiting;
      waiting = [];
      draw(batches);
    });
  };
}

export class Board {
  private readonly rows = new Map<number, Row & { first: number }>();
  private readonly changed = new Set<number>();
  // A ring: `made` points were ever added, the latest at `(made - 1) % LINE_POINTS`.
  private readonly ring = new Float64Array(LINE_POINTS);
  private made = 0;

  apply(ticks: Tick[]): void {
    for (const [index, value, line] of ticks) {
      const row = this.rows.get(index);
      if (row) {
        row.value = value;
        row.change = value - row.first;
        row.updates += 1;
      } else {
        this.rows.set(index, { first: value, value, change: 0, updates: 1 });
      }
      this.changed.add(index);
      this.ring[this.made % LINE_POINTS] = line / 100;
      this.made += 1;
    }
  }

  /** The rows that changed since the last call. */
  takeChanged(): [number, Row][] {
    const changed = [...this.changed].map((index): [number, Row] => {
      const { value, change, updates } = this.rows.get(index)!;
      return [index, { value, change, updates }];
    });
    this.changed.clear();
    return changed;
  }

  /** The line's latest points, oldest first: where each is in the stream, and its value. */
  line(): [Float64Array, Float64Array] {
    const length = Math.min(this.made, LINE_POINTS);
    const at = new Float64Array(length);
    const points = new Float64Array(length);
    for (let i = 0; i < length; i++) {
      const index = this.made - length + i;
      at[i] = index + 1;
      points[i] = this.ring[index % LINE_POINTS];
    }
    return [at, points];
  }
}

/** Hundredths as the table writes them, `100.25`. */
export function hundredths(value: number): string {
  return (value / 100).toFixed(2);
}
