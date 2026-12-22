import type { AgentDef, TaskStep } from '@helmsmith/flow-spec';
import { useEffect, useId, useState } from 'react';
import {
  type AgentProgram,
  EFFORTS,
  editableAgent,
  hiddenSettings,
  type SkillPack,
  skillPacksOf,
  withCurrent,
  withInstructions,
  withSetting,
  withSkillPacks,
} from '../agent-model.ts';
import { CommitInput } from './ExpressionField.tsx';
import { JsonField } from './JsonField.tsx';

/**
 * The form of an agent step: role, program, model, effort and
 * instructions. What it does not show (`accepts`, `bootstrap`, …) is
 * named under it and kept as it is; `{ } json` keeps the raw editor, as
 * everywhere, and is the only editor of a shape the form cannot read.
 */
export function AgentField({
  config,
  programs,
  skillPacks,
  onApply,
}: {
  config: TaskStep['config'];
  programs?: readonly AgentProgram[];
  skillPacks?: readonly SkillPack[];
  onApply: (config: TaskStep['config']) => void;
}) {
  const [mode, setMode] = useState<'visual' | 'json'>('visual');
  const id = useId();
  const agent = editableAgent(config);
  const hidden = agent ? hiddenSettings(agent, (skillPacks?.length ?? 0) > 0) : [];
  const visual = mode === 'visual' && agent !== null;
  const apply = (next: AgentDef) => onApply({ ...config, agent: next } as TaskStep['config']);

  return (
    <div className="mb-3">
      <div className="mb-1 flex items-center justify-between">
        <span className="field-label">agent</span>
        {agent !== null && (
          <button
            type="button"
            className="mode-toggle"
            onClick={() => setMode((m) => (m === 'visual' ? 'json' : 'visual'))}
          >
            {mode === 'visual' ? '{ } json' : '⊞ visual'}
          </button>
        )}
      </div>
      {!visual ? (
        <JsonField
          label=""
          value={config}
          rows={10}
          onApply={(parsed) => onApply(parsed as TaskStep['config'])}
        />
      ) : (
        <div className="agent-form">
          <div className="agent-row">
            <label className="field-label" htmlFor={`${id}-role`}>
              role
            </label>
            <CommitInput
              className="input"
              id={`${id}-role`}
              value={agent.role ?? ''}
              placeholder="Reviewer"
              onCommit={(role) => apply({ ...agent, role: role.trim() })}
            />
          </div>
          <div className="agent-row">
            <label className="field-label" htmlFor={`${id}-program`}>
              program
            </label>
            {programs && programs.length > 0 ? (
              <select
                className="select"
                id={`${id}-program`}
                value={agent.adapter ?? ''}
                onChange={(e) => apply({ ...agent, adapter: e.target.value })}
              >
                {withCurrent(
                  programs.map((p) => ({ value: p.adapter, label: p.label })),
                  agent.adapter ?? '',
                ).map((c) => (
                  <option key={c.value} value={c.value}>
                    {c.label}
                  </option>
                ))}
              </select>
            ) : (
              <CommitInput
                className="input"
                id={`${id}-program`}
                value={agent.adapter ?? ''}
                placeholder="claude-sdk"
                onCommit={(adapter) => apply({ ...agent, adapter: adapter.trim() })}
              />
            )}
          </div>
          <div className="agent-pair">
            <div className="agent-row">
              <label className="field-label" htmlFor={`${id}-model`}>
                model
              </label>
              <CommitInput
                className="input"
                id={`${id}-model`}
                value={(agent.config?.model as string | undefined) ?? ''}
                placeholder={agent.accepts === undefined ? 'default' : 'from accepts'}
                onCommit={(model) => apply(withSetting(agent, 'model', model))}
              />
            </div>
            <div className="agent-row">
              <label className="field-label" htmlFor={`${id}-effort`}>
                effort
              </label>
              <select
                className="select"
                id={`${id}-effort`}
                value={(agent.config?.effort as string | undefined) ?? ''}
                onChange={(e) => apply(withSetting(agent, 'effort', e.target.value))}
              >
                <option value="">default</option>
                {withCurrent(
                  EFFORTS.map((e) => ({ value: e, label: e })),
                  (agent.config?.effort as string | undefined) ?? '',
                ).map((c) => (
                  <option key={c.value} value={c.value}>
                    {c.label}
                  </option>
                ))}
              </select>
            </div>
          </div>
          <div className="agent-row">
            <label className="field-label" htmlFor={`${id}-instructions`}>
              instructions
            </label>
            <Instructions
              id={`${id}-instructions`}
              value={agent.systemPrompt ?? ''}
              onCommit={(text) => apply(withInstructions(agent, text))}
            />
          </div>
          {skillPacks && skillPacks.length > 0 && (
            <SkillPacks
              offered={skillPacks}
              chosen={skillPacksOf(agent)}
              onChange={(packs) => apply(withSkillPacks(agent, packs))}
            />
          )}
          {hidden.length > 0 && (
            <p className="agent-note">
              Also set, in {'{ } json'}: {hidden.join(', ')}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

/** The skill packs of one agent: the host's own choice, or a list. A pack
 *  the flow names and the host does not offer stays listed. */
function SkillPacks({
  offered,
  chosen,
  onChange,
}: {
  offered: readonly SkillPack[];
  chosen: readonly string[] | undefined;
  onChange: (packs: readonly string[] | undefined) => void;
}) {
  const names = [...new Set([...offered.map((p) => p.name), ...(chosen ?? [])])];
  const label = (name: string) =>
    offered.find((p) => p.name === name)?.label ?? `${name} (not offered here)`;
  return (
    <fieldset className="agent-row">
      <legend className="field-label">skill packs</legend>
      <label className="agent-check">
        <input
          type="checkbox"
          checked={chosen === undefined}
          onChange={(e) => onChange(e.target.checked ? undefined : offered.map((p) => p.name))}
        />
        same as the workspace
      </label>
      {chosen !== undefined &&
        names.map((name) => (
          <label key={name} className="agent-check nested">
            <input
              type="checkbox"
              checked={chosen.includes(name)}
              onChange={(e) =>
                onChange(names.filter((n) => (n === name ? e.target.checked : chosen.includes(n))))
              }
            />
            {label(name)}
          </label>
        ))}
    </fieldset>
  );
}

/** Blur-commit prose, following the value when it changes elsewhere. */
function Instructions({
  id,
  value,
  onCommit,
}: {
  id: string;
  value: string;
  onCommit: (text: string) => void;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => {
    if (text !== value) onCommit(text);
  };
  return (
    <textarea
      id={id}
      className="prose"
      rows={8}
      value={text}
      placeholder="What this agent should do"
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') commit();
      }}
    />
  );
}
