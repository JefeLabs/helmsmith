// The throughput page: a canvas line and a table of 200 rows, fed by the bare window as a document tab is fed.
// The host pushes batches of ticks; the page draws at most once a frame, only the rows that changed, and says
// which batch it drew.
import "uplot/dist/uPlot.min.css";
import uPlot from "uplot";
import { Board, hundredths, onePerFrame, type Tick } from "./board";

const ROWS = 200;

type Batch = { batch: number; ticks: Tick[] };
type LiveWindow = {
  __helmsmithOnEvent?: (event: { type?: unknown; data?: unknown } | null) => void;
  ipc?: { postMessage(message: string): void };
};

const page = window as unknown as LiveWindow;
const say = (message: object) => page.ipc?.postMessage(JSON.stringify(message));

const board = new Board();

const body = document.querySelector("tbody")!;
const cells = Array.from({ length: ROWS }, (_, index) => {
  const row = body.insertRow();
  const [name, ...values] = [0, 1, 2, 3].map(() => row.insertCell());
  name.textContent = `Row ${index + 1}`;
  return values;
});

const frame = document.getElementById("line")!;
const size = () => ({ width: frame.clientWidth, height: frame.clientHeight });
const plot = new uPlot(
  {
    ...size(),
    scales: { x: { time: false } },
    axes: [{ show: false }, {}],
    series: [{}, { stroke: "steelblue", width: 2 }],
    legend: { show: false },
    cursor: { show: false },
  },
  [[], []],
  frame,
);
new ResizeObserver(() => plot.setSize(size())).observe(frame);

const push = onePerFrame<Batch>(requestAnimationFrame, (batches) => {
  for (const { ticks } of batches) board.apply(ticks);
  for (const [index, row] of board.takeChanged()) {
    const [last, change, updates] = cells[index];
    last.textContent = hundredths(row.value);
    change.textContent = hundredths(row.change);
    updates.textContent = String(row.updates);
  }
  plot.setData(board.line());
  say({ kind: "drew", batch: batches[batches.length - 1].batch });
});

page.__helmsmithOnEvent = (event) => {
  if (event?.type === "live") push(event.data as Batch);
};
say({ kind: "ready" });
