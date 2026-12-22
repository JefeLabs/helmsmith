// @vitest-environment node
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { HttpAgent } from "@ag-ui/client";
import { describe, expect, it } from "vitest";
import { CHAT_PART_KINDS } from "./generated/chat";

const golden = (name: string) =>
  fileURLToPath(new URL(`../../crates/contracts/chat-adapters/tests/fixtures/${name}`, import.meta.url));

type Message = {
  id: string;
  role: string;
  content?: unknown;
  activityType?: string;
  toolCallId?: string;
  toolCalls?: Array<{ id: string; function: { name: string; arguments: string } }>;
};

type Run = {
  messages: Message[];
  logged: unknown[][];
  finished: Array<{ outcome: string }>;
  runErrors: Array<{ message: string; code?: string }>;
  failed: string[];
  rejected: unknown;
};

/** Runs one golden through the real client's HttpAgent, its fetch answering the golden's bytes. */
async function run(name: string): Promise<Run> {
  const bytes = readFileSync(golden(name));
  const logged: unknown[][] = [];
  const warn = console.warn;
  const error = console.error;
  console.warn = (...args: unknown[]) => logged.push(["warn", ...args]);
  console.error = (...args: unknown[]) => logged.push(["error", ...args]);
  const agent = new HttpAgent({
    url: "http://127.0.0.1:1/v1/agents/a1/chat/ag-ui",
    threadId: "a1",
    fetch: async () => new Response(bytes, { status: 200, headers: { "content-type": "text/event-stream" } }),
  });
  const out: Run = { messages: [], logged, finished: [], runErrors: [], failed: [], rejected: undefined };
  try {
    await agent.runAgent(
      { runId: "run-1" },
      {
        onRunFinishedEvent: (p) => {
          out.finished.push({ outcome: p.outcome });
        },
        onRunErrorEvent: (p) => {
          out.runErrors.push({ message: p.event.message, code: p.event.code });
        },
        onRunFailed: (p) => {
          out.failed.push(String(p.error));
        },
      },
    );
  } catch (e) {
    out.rejected = e;
  } finally {
    console.warn = warn;
    console.error = error;
  }
  out.messages = agent.messages as Message[];
  return out;
}

describe("the AG-UI goldens through the real @ag-ui/client", () => {
  for (const name of ["ag_ui_golden.sse", "ag_ui_coverage_golden.sse", "ag_ui_stopped_golden.sse"]) {
    it(`${name} runs with no warning and no error`, async () => {
      const r = await run(name);
      expect(r.logged).toEqual([]);
      expect(r.runErrors).toEqual([]);
      expect(r.failed).toEqual([]);
      expect(r.rejected).toBeUndefined();
      expect(r.finished).toHaveLength(1);
    });
  }

  it("gives every message its own id, and keeps a call and its result after the call's last snapshot", async () => {
    for (const name of ["ag_ui_golden.sse", "ag_ui_coverage_golden.sse"]) {
      const { messages } = await run(name);
      const ids = messages.map((m) => m.id);
      expect(new Set(ids).size).toBe(ids.length);
    }
    const { messages } = await run("ag_ui_golden.sse");
    const activity = messages.find((m) => m.id === "m3");
    expect(activity?.role).toBe("activity");
    expect(activity?.activityType).toBe("helmsmith.tool_call");
    const call = messages.find((m) => m.id === "m3:call");
    expect(call?.role).toBe("assistant");
    expect(call?.toolCalls?.map((c) => [c.id, c.function.name])).toEqual([["m3", "Bash"]]);
    const result = messages.find((m) => m.id === "m3:result");
    expect(result?.role).toBe("tool");
    expect(result?.toolCallId).toBe("m3");
    expect(result?.content).toBe("test result: ok. 12 passed");
  });

  it("takes a card's events inside an open text and an open thought", async () => {
    const { messages, logged } = await run("ag_ui_coverage_golden.sse");
    expect(logged).toEqual([]);
    // m5 and m6 each took a call's revision between their two deltas.
    expect(messages.find((m) => m.id === "m5")).toMatchObject({ role: "assistant", content: "Still going." });
    expect(messages.find((m) => m.id === "m6")).toMatchObject({ role: "reasoning", content: "Hmm, and then." });
    expect(messages.find((m) => m.id === "m4:call")?.toolCalls?.[0]?.id).toBe("m4");
  });

  it("holds the text, the reasoning, the call with its result, and one activity per kind", async () => {
    const { messages } = await run("ag_ui_coverage_golden.sse");
    expect(messages.find((m) => m.id === "m1")).toMatchObject({ role: "assistant", content: "Let me look." });
    expect(messages.find((m) => m.id === "m2")).toMatchObject({ role: "reasoning" });
    expect(messages.find((m) => m.id === "m3:result")).toMatchObject({ role: "tool", toolCallId: "m3" });
    const activities = messages.filter((m) => m.role === "activity").map((m) => m.activityType);
    for (const kind of CHAT_PART_KINDS) {
      if (kind === "text" || kind === "thought") {
        continue;
      }
      expect(activities).toContain(`helmsmith.${kind}`);
    }
    expect(activities.filter((a) => a === "helmsmith.line")).toHaveLength(2);
  });

  it("reports a stopped run's cancelled outcome to the run-finished callback", async () => {
    // 1.0.6 gives the outcome's type as the callback's `outcome`.
    const r = await run("ag_ui_stopped_golden.sse");
    expect(r.finished).toEqual([{ outcome: "cancelled" }]);
    expect(r.messages).toMatchObject([{ id: "m1", role: "assistant", content: "Reading the" }]);
  });

  it("reports a failed run and a lagged one to the run-error callback, and does not reject", async () => {
    const failed = await run("ag_ui_failed_golden.sse");
    expect(failed.runErrors).toEqual([{ message: "The agent stopped unexpectedly.", code: "turn_failed" }]);
    expect(failed.messages.find((m) => m.id === "f1")?.content).toBe("Agent process failed: the stream ended");
    const lagged = await run("ag_ui_lagged_golden.sse");
    expect(lagged.runErrors).toEqual([
      { message: "The stream fell behind; the full reply will appear when the agent finishes.", code: "lagged" },
    ]);
    // 1.0.6 resolves runAgent after a RUN_ERROR and calls no run-failed callback.
    for (const r of [failed, lagged]) {
      expect(r.rejected).toBeUndefined();
      expect(r.failed).toEqual([]);
      expect(r.finished).toEqual([]);
      expect(r.logged).toEqual([]);
    }
    expect(lagged.messages.find((m) => m.id === "m1:result")?.content).toBe("");
  });
});
