import { expect, test } from "vitest";
import { Board, hundredths, LINE_POINTS, onePerFrame, type Tick } from "./board";

/** Frames that run when the test says so. */
function frames() {
  let asked: (() => void)[] = [];
  return {
    ask: (frame: () => void) => void asked.push(frame),
    count: () => asked.length,
    run() {
      const now = asked;
      asked = [];
      for (const frame of now) frame();
    },
  };
}

test("batches that come between two frames are drawn once, in order", () => {
  const screen = frames();
  const drawn: number[][] = [];
  const push = onePerFrame<number>(screen.ask, (batches) => drawn.push(batches));
  push(1);
  push(2);
  expect([screen.count(), drawn]).toEqual([1, []]);
  screen.run();
  expect(drawn).toEqual([[1, 2]]);
  expect(screen.count()).toBe(0);
  push(3);
  screen.run();
  expect(drawn).toEqual([[1, 2], [3]]);
});

test("a board keeps each row's latest value, its change and its count", () => {
  const board = new Board();
  board.apply([[3, 100, 1], [4, 50, 2], [3, 90, 3]]);
  expect(board.takeChanged()).toEqual([
    [3, { value: 90, change: -10, updates: 2 }],
    [4, { value: 50, change: 0, updates: 1 }],
  ]);
  expect(board.takeChanged()).toEqual([]);
  board.apply([[4, 60, 4]]);
  expect(board.takeChanged()).toEqual([[4, { value: 60, change: 10, updates: 2 }]]);
});

test("the line keeps its latest points, as units", () => {
  const board = new Board();
  board.apply([[0, 1, 150], [0, 1, 250]]);
  expect(board.line().map((axis) => [...axis])).toEqual([[1, 2], [1.5, 2.5]]);
  const many = Array.from({ length: LINE_POINTS }, (_, i): Tick => [0, 1, i * 100]);
  board.apply(many);
  const [at, points] = board.line();
  expect([points.length, points[0], points[LINE_POINTS - 1]]).toEqual([LINE_POINTS, 0, LINE_POINTS - 1]);
  expect([at[0], at[LINE_POINTS - 1]]).toEqual([3, LINE_POINTS + 2]);
});

test("hundredths are written with their sign", () => {
  expect([0, 5, 10025, -5, -10025].map(hundredths)).toEqual(["0.00", "0.05", "100.25", "-0.05", "-100.25"]);
});
