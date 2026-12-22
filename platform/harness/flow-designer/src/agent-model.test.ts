import type { AgentDef } from '@helmsmith/flow-spec';
import { describe, expect, it } from 'vitest';
import {
  editableAgent,
  hiddenSettings,
  skillPacksOf,
  withCurrent,
  withInstructions,
  withSetting,
  withSkillPacks,
} from './agent-model.ts';
import { newStep } from './graph-model.ts';

const agent: AgentDef = {
  id: 'a',
  role: 'Reviewer',
  adapter: 'claude-code-cli',
  systemPrompt: 'Review it.',
  accepts: ['anthropic:some-model'],
  config: { model: 'some-model', endpoint: 'x' },
};

describe('the agent form', () => {
  it('sets and removes a setting, keeping the rest', () => {
    expect(withSetting(agent, 'effort', 'high').config).toEqual({
      model: 'some-model',
      endpoint: 'x',
      effort: 'high',
    });
    expect(withSetting(agent, 'model', '  ')).toEqual({ ...agent, config: { endpoint: 'x' } });
  });
  it('drops a config left with nothing', () => {
    const only = { ...agent, config: { model: 'm' } };
    expect('config' in withSetting(only, 'model', '')).toBe(false);
  });
  it('drops empty instructions and keeps their text as typed', () => {
    expect('systemPrompt' in withInstructions(agent, ' \n')).toBe(false);
    expect(withInstructions(agent, 'a\n b\n').systemPrompt).toBe('a\n b\n');
  });
  it('names what it does not show', () => {
    expect(hiddenSettings(agent)).toEqual(['accepts', 'config.endpoint']);
  });
  it('leaves a shape it cannot read to the JSON editor', () => {
    expect(editableAgent({ agent })).toBe(agent);
    for (const odd of [
      {},
      { agent: [] },
      { agent: { ...agent, systemPrompt: 3 } },
      { agent: { ...agent, config: { model: 3 } } },
      { agent: { ...agent, config: [] } },
    ]) {
      expect(editableAgent(odd)).toBeNull();
    }
  });
  it('keeps a value in use that is not offered', () => {
    const offered = [{ value: 'claude-code-cli', label: 'Claude Code' }];
    expect(withCurrent(offered, 'claude-sdk').map((c) => c.value)).toEqual([
      'claude-code-cli',
      'claude-sdk',
    ]);
    expect(withCurrent(offered, 'claude-code-cli')).toEqual(offered);
  });
  it("tells the host's packs from none and from a list", () => {
    expect(skillPacksOf(agent)).toBeUndefined();
    const none = withSkillPacks(agent, []);
    expect(none.config).toEqual({ ...agent.config, skillPacks: [] });
    expect(skillPacksOf(none)).toEqual([]);
    expect(withSkillPacks(none, undefined)).toEqual(agent);
    const bare = { id: 'a', role: 'r', adapter: 'x' };
    expect(withSkillPacks(withSkillPacks(bare, ['p']), undefined)).toEqual(bare);
    expect(hiddenSettings(none)).toContain('config.skillPacks');
    expect(hiddenSettings(none, true)).not.toContain('config.skillPacks');
    expect(editableAgent({ agent: { ...agent, config: { skillPacks: 'p' } } })).toBeNull();
  });
  it('gives a new step the host program, or the default', () => {
    const adapter = (s: ReturnType<typeof newStep>) =>
      (s.config as { agent: AgentDef }).agent.adapter;
    expect(adapter(newStep('agent', []))).toBe('claude-sdk');
    expect(adapter(newStep('agent', [], 'claude-code-cli'))).toBe('claude-code-cli');
  });
});
