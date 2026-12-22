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
  posted: Record<string, unknown>;
  logged: unknown[][];
  finished: Array<{ outcome: string }>;
  runErrors: Array<{ message: string; code?: string }>;
  failed: string[];
  rejected: unknown;
};

/** Runs one golden through the real client's HttpAgent, its fetch answering the golden's bytes. */
async function run(name: string): Promise<Run> {
  return runBytes(readFileSync(golden(name), "utf8"));
}

/** Runs `bytes` as a stream through the real client's HttpAgent, the person's message `hi` before it. */
async function runBytes(bytes: string): Promise<Run> {
  const logged: unknown[][] = [];
  const warn = console.warn;
  const error = console.error;
  console.warn = (...args: unknown[]) => logged.push(["warn", ...args]);
  console.error = (...args: unknown[]) => logged.push(["error", ...args]);
  let posted: Record<string, unknown> = {};
  const agent = new HttpAgent({
    url: "http://127.0.0.1:1/v1/agents/a1/chat/ag-ui",
    threadId: "a1",
    initialMessages: [{ id: "u1", role: "user", content: "hi" }],
    fetch: async (_url, init) => {
      posted = JSON.parse(String(init.body)) as Record<string, unknown>;
      return new Response(bytes, { status: 200, headers: { "content-type": "text/event-stream" } });
    },
  });
  const out: Run = { messages: [], posted: {}, logged, finished: [], runErrors: [], failed: [], rejected: undefined };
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
  out.messages = (agent.messages as Message[]).filter((m) => m.id !== "u1");
  out.posted = posted;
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

  it("takes a call's start and result inside an open text, and a call's start inside an open thought", async () => {
    const { messages, logged } = await run("ag_ui_coverage_golden.sse");
    expect(logged).toEqual([]);
    // m4 started and was answered between m5's deltas; m7 started between m6's.
    expect(messages.find((m) => m.id === "m5")).toMatchObject({ role: "assistant", content: "Still going." });
    expect(messages.find((m) => m.id === "m4:call")?.toolCalls?.[0]?.id).toBe("m4");
    expect(messages.find((m) => m.id === "m4:result")).toMatchObject({ role: "tool", toolCallId: "m4" });
    expect(messages.find((m) => m.id === "m6")).toMatchObject({ role: "reasoning", content: "Hmm, and then." });
    expect(messages.find((m) => m.id === "m7:call")?.toolCalls?.[0]?.id).toBe("m7");
    expect(messages.find((m) => m.id === "m7:result")).toMatchObject({ role: "tool", toolCallId: "m7" });
  });

  it("takes the daemon's keep-alive comments between events", async () => {
    const text = readFileSync(golden("ag_ui_golden.sse"), "utf8");
    const events = text.split("\n\n").filter((e) => e !== "");
    // After the run's start, and in the middle of the text.
    const middle = events.findIndex((e) => e.includes('"TEXT_MESSAGE_START"')) + 1;
    const spliced = [...events.slice(0, 1), ": keep-alive", ...events.slice(1, middle), ": keep-alive", ...events.slice(middle)];
    const plain = await run("ag_ui_golden.sse");
    const alive = await runBytes(`${spliced.join("\n\n")}\n\n`);
    expect(alive.logged).toEqual([]);
    expect(alive.failed).toEqual([]);
    expect(alive.finished).toEqual([{ outcome: "success" }]);
    expect(alive.messages).toEqual(plain.messages);
  });

  it("reports a broken stream, so the checks above can fail", async () => {
    const broken =
      'data: {"type":"RUN_STARTED","threadId":"a1","runId":"run-1"}\n\n' +
      'data: {"type":"TEXT_MESSAGE_CONTENT","messageId":"zz","delta":"x"}\n\n' +
      'data: {"type":"RUN_FINISHED","threadId":"a1","runId":"run-1"}\n\n';
    const r = await runBytes(broken);
    expect(r.rejected).toBeDefined();
    expect(r.failed).toHaveLength(1);
    expect(r.logged.length).toBeGreaterThan(0);
  });

  it("posts the fields the daemon reads", async () => {
    // The route reads threadId, runId, the last message, forwardedProps and resume; the rest is ignored.
    const { posted } = await run("ag_ui_golden.sse");
    expect(posted.threadId).toBe("a1");
    expect(posted.runId).toBe("run-1");
    expect(posted.messages).toEqual([{ id: "u1", role: "user", content: "hi" }]);
    expect(posted.forwardedProps).toEqual({});
    expect(posted.resume ?? []).toEqual([]);
  });

  it("holds the text, the reasoning, the call with its result, and one activity per kind", async () => {
    const { messages } = await run("ag_ui_coverage_golden.sse");
    expect(messages.find((m) => m.id === "m1")).toMatchObject({ role: "assistant", content: "Let me look." });
    expect(messages.find((m) => m.id === "m2")).toMatchObject({ role: "reasoning" });
    expect(messages.find((m) => m.id === "m3:result")).toMatchObject({ role: "tool", toolCallId: "m3" });
    const call = messages.find((m) => m.id === "m3:call")?.toolCalls?.[0];
    expect(JSON.parse(call?.function.arguments ?? "null")).toEqual({ command: "cargo test" });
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
