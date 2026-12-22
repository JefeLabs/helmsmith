// @vitest-environment node
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { readUIMessageStream, type UIMessage } from "ai";
import { describe, expect, it } from "vitest";
import { decodeTabEvent } from "./api";
import { CHAT_FRAME_TYPES, CHAT_PART_KINDS } from "./generated/chat";
import { AGENT_STATES, ROLES, isAgentProgram, isAgentState, isRole } from "./generated/wire";
import { makeTransport } from "./transport";

const SSE_FIXTURE = fileURLToPath(new URL("../../crates/daemons/runtime/tests/fixtures/ui_stream_golden.sse", import.meta.url));
const CARDS_FIXTURE = fileURLToPath(
  new URL("../../crates/daemons/runtime/tests/fixtures/ui_stream_cards_golden.sse", import.meta.url),
);
const CHAT_GOLDEN = fileURLToPath(new URL("../../crates/daemons/runtime/tests/fixtures/chat_golden.jsonl", import.meta.url));
const fixture = (name: string) =>
  fileURLToPath(new URL(`../../crates/daemons/runtime/tests/fixtures/${name}`, import.meta.url));
const WIRE_GOLDEN = fileURLToPath(new URL("../../crates/daemons/runtime/tests/fixtures/wire_golden.json", import.meta.url));

/** Reads an SSE golden through the app's own transport and the SDK's reader, as the app does. */
async function readGolden(path: string): Promise<{ errors: unknown[]; last: UIMessage | undefined; count: number }> {
  const bytes = readFileSync(path);
  const realFetch = globalThis.fetch;
  globalThis.fetch = (async () =>
    new Response(bytes, {
      status: 200,
      headers: { "content-type": "text/event-stream", "x-vercel-ai-ui-message-stream": "v1" },
    })) as typeof fetch;
  try {
    const transport = makeTransport({ baseUrl: "http://127.0.0.1:1", token: "t", agentId: "a" });
    const chunks = await transport.sendMessages({
      chatId: "c",
      messageId: undefined,
      trigger: "submit-message",
      messages: [{ id: "u", role: "user", parts: [{ type: "text", text: "hi" }] }],
      abortSignal: undefined,
    });
    const errors: unknown[] = [];
    let last: UIMessage | undefined;
    let count = 0;
    for await (const m of readUIMessageStream({ stream: chunks, onError: (e) => errors.push(e), terminateOnError: true })) {
      last = m;
      count++;
    }
    return { errors, last, count };
  } finally {
    globalThis.fetch = realFetch;
  }
}

describe("wire contract with the Rust encoder", () => {
  it("the SDK's own transport parser turns the golden stream into one assistant message", async () => {
    const bytes = readFileSync(SSE_FIXTURE);
    const text = bytes.toString("utf8");
    const expected = text
      .split("\n")
      .filter((l) => l.startsWith("data: {"))
      .map((l) => JSON.parse(l.slice(6)) as { type: string; delta?: string })
      .filter((c) => c.type === "text-delta")
      .map((c) => c.delta)
      .join("");
    expect(expected.length).toBeGreaterThan(0);

    const { errors, last, count } = await readGolden(SSE_FIXTURE);
    expect(count).toBeGreaterThan(0);
    expect(errors).toEqual([]);
    expect(last?.role).toBe("assistant");
    expect(last?.id).toBe("msg_golden");
    const parts = last!.parts.filter((p) => p.type === "text");
    expect(parts).toHaveLength(1);
    expect((parts[0] as { text: string }).text).toBe(expected);
  });

  it("the SDK's own reader turns the cards golden into one message with its parts", async () => {
    const { errors, last, count } = await readGolden(CARDS_FIXTURE);
    expect(count).toBeGreaterThan(0);
    expect(errors).toEqual([]);
    expect(last?.id).toBe("msg_cards");
    const parts = last!.parts.filter((p) => p.type !== "step-start");
    expect(parts.map((p) => p.type)).toEqual(["reasoning", "text", "data-part"]);
    expect((parts[0] as { text: string }).text).toBe("Reading the tests first.");
    expect((parts[1] as { text: string }).text).toBe("All 12 tests pass.");
    const card = parts[2] as { id?: string; data: { rev: number; part: { status: string } } };
    expect(card.id).toBe("m3");
    expect(card.data.rev).toBe(1);
    expect(card.data.part.status).toBe("completed");
    expect(last!.parts.some((p) => p.type === "data-thinking")).toBe(false);
  });

  it("the SDK's own reader takes the stopped golden with no error", async () => {
    const { errors, last } = await readGolden(fixture("ui_stream_stopped_golden.sse"));
    expect(errors).toEqual([]);
    const texts = last!.parts.filter((p) => p.type === "text");
    expect(texts.map((p) => (p as { text: string }).text)).toEqual(["Reading the"]);
  });

  it("the SDK's own reader keeps a cut thought's tail in its reasoning", async () => {
    const path = fixture("ui_stream_cut_thought_golden.sse");
    const joined = readFileSync(path, "utf8")
      .split("\n")
      .filter((l) => l.startsWith("data: {"))
      .map((l) => JSON.parse(l.slice(6)) as { type: string; delta?: string })
      .filter((c) => c.type === "reasoning-delta")
      .map((c) => c.delta)
      .join("");
    const { errors, last } = await readGolden(path);
    expect(errors).toEqual([]);
    const reasoning = last!.parts.filter((p) => p.type === "reasoning");
    expect(reasoning).toHaveLength(1);
    expect((reasoning[0] as { text: string }).text).toBe(joined);
  });

  it("the SDK's own reader keeps one data part of every kind in the coverage golden", async () => {
    const { errors, last } = await readGolden(fixture("ui_stream_coverage_golden.sse"));
    expect(errors).toEqual([]);
    const parts = last!.parts.filter((p) => p.type !== "step-start");
    expect(parts.filter((p) => p.type === "text")).toHaveLength(1);
    expect(parts.filter((p) => p.type === "reasoning")).toHaveLength(1);
    const cards = parts.filter((p) => p.type === "data-part") as Array<{ data: { kind: string } }>;
    const want = CHAT_PART_KINDS.filter((k) => k !== "text" && k !== "thought");
    expect(cards.map((c) => c.data.kind)).toEqual([...want, "unknown"]);
  });

  it("validates golden JSON fixtures generated from Rust wire types", () => {
    const doc = JSON.parse(readFileSync(WIRE_GOLDEN, "utf8")) as {
      agents: Array<{ state: unknown; program?: unknown }>;
      messages: Array<{ role: unknown }>;
      events: Array<{ kind: { type: string; data: unknown } }>;
      error: { error: unknown; message: unknown };
      health: { schema_hash?: unknown };
    };
    expect(doc.agents.map((a) => a.state)).toEqual([...AGENT_STATES]);
    for (const a of doc.agents) {
      expect(isAgentState(a.state)).toBe(true);
      expect(isAgentProgram(a.program)).toBe(true);
    }
    expect(doc.messages.map((m) => m.role)).toEqual([...ROLES]);
    for (const m of doc.messages) {
      expect(isRole(m.role)).toBe(true);
    }
    const decoded = doc.events.map((e) => decodeTabEvent(e.kind));
    expect(decoded.filter((d) => d !== null)).toHaveLength(3); // agent_updated, message_appended, agent_closed
    expect(typeof doc.error.error).toBe("string");
    expect(typeof doc.error.message).toBe("string");
    expect(typeof doc.health.schema_hash).toBe("string");
  });

  // Both lists and the golden come from contractgen: a tripwire for a hand edit, not a proof.
  it("the chat golden uses only the frame types and kinds chat.ts names", () => {
    const lines = readFileSync(CHAT_GOLDEN, "utf8").trimEnd().split("\n");
    expect(lines.length).toBeGreaterThan(0);
    const frameTypes: ReadonlySet<string> = new Set(CHAT_FRAME_TYPES);
    const kinds: ReadonlySet<string> = new Set(CHAT_PART_KINDS);
    for (const line of lines) {
      const frame = JSON.parse(line) as { type: string; message?: { kind?: string | null } };
      expect(frameTypes.has(frame.type)).toBe(true);
      const kind = frame.message?.kind;
      if (kind !== undefined && kind !== null) {
        expect(kinds.has(kind)).toBe(true);
      }
    }
  });
});
