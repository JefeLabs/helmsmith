/**
 * Pure semantics behind the agent form. The form edits the settings a
 * person changes often; everything else an agent may hold (`accepts`,
 * `bootstrap`, a host's own `config` keys, …) is carried through as it
 * is, and stays editable as JSON.
 */
import type { AgentDef } from '@helmsmith/flow-spec';

/** A program a new or existing agent step may run on. */
export interface AgentProgram {
  /** The adapter id written to the flow, e.g. `claude-code-cli`. */
  adapter: string;
  /** What the person reads, e.g. `Claude Code`. */
  label: string;
}

/** A bundle of skills the host can give an agent. */
export interface SkillPack {
  /** The name written to the flow, e.g. `superpowers`. */
  name: string;
  /** What the person reads. */
  label: string;
}

/** The adapter of a new agent step when the host names no programs. */
export const DEFAULT_ADAPTER = 'claude-sdk';

export const EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'] as const;

/** Keys of an agent the form shows; `id` follows the step's. */
const SHOWN = new Set(['id', 'role', 'adapter', 'systemPrompt', 'config']);
const SHOWN_CONFIG = new Set(['model', 'effort']);

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/** The agent the form can edit, or null when the JSON holds a shape it
 *  would have to guess about. */
export function editableAgent(config: unknown): AgentDef | null {
  if (!isRecord(config) || !isRecord(config.agent)) return null;
  const { agent } = config;
  const textOrAbsent = (v: unknown) => v === undefined || typeof v === 'string';
  if (!textOrAbsent(agent.role) || !textOrAbsent(agent.adapter)) return null;
  if (!textOrAbsent(agent.systemPrompt)) return null;
  if (agent.config !== undefined) {
    if (!isRecord(agent.config)) return null;
    if (!textOrAbsent(agent.config.model) || !textOrAbsent(agent.config.effort)) return null;
    const packs = agent.config.skillPacks;
    if (packs !== undefined && !(Array.isArray(packs) && packs.every((p) => typeof p === 'string')))
      return null;
  }
  return agent as unknown as AgentDef;
}

/** The agent with its instructions set; none removes the field. */
export function withInstructions(agent: AgentDef, text: string): AgentDef {
  const { systemPrompt: _, ...rest } = agent;
  return text.trim() === '' ? rest : { ...agent, systemPrompt: text };
}

/** The agent with `config.model` or `config.effort` set. Empty removes
 *  the key, and a `config` left with nothing goes too. */
export function withSetting(agent: AgentDef, key: 'model' | 'effort', value: string): AgentDef {
  const { [key]: _, ...others } = agent.config ?? {};
  const next = value.trim() === '' ? others : { ...agent.config, [key]: value.trim() };
  const { config: __, ...rest } = agent;
  return Object.keys(next).length === 0 ? rest : { ...agent, config: next };
}

/** The packs this agent names; undefined when it leaves them to the
 *  host, which is not the same as an empty list: that is none. */
export function skillPacksOf(agent: AgentDef): readonly string[] | undefined {
  return agent.config?.skillPacks as readonly string[] | undefined;
}

/** The agent with exactly these packs; undefined leaves them to the host. */
export function withSkillPacks(agent: AgentDef, packs: readonly string[] | undefined): AgentDef {
  const { skillPacks: _, ...others } = agent.config ?? {};
  const next = packs === undefined ? others : { ...agent.config, skillPacks: [...packs] };
  const { config: __, ...rest } = agent;
  return Object.keys(next).length === 0 ? rest : { ...agent, config: next };
}

/** What the agent holds that the form does not show, by name. The packs
 *  are shown only by a host that offers some. */
export function hiddenSettings(agent: AgentDef, packsShown = false): string[] {
  return [
    ...Object.keys(agent).filter((k) => !SHOWN.has(k)),
    ...Object.keys(agent.config ?? {})
      .filter((k) => !SHOWN_CONFIG.has(k) && !(packsShown && k === 'skillPacks'))
      .map((k) => `config.${k}`),
  ];
}

/** The choices of a select, with the value in use kept even when it is
 *  not one of them, so opening the form never changes a flow. */
export function withCurrent<T extends { value: string; label: string }>(
  choices: readonly T[],
  current: string,
): { value: string; label: string }[] {
  if (current === '' || choices.some((c) => c.value === current)) return [...choices];
  return [...choices, { value: current, label: `${current} (not offered here)` }];
}
