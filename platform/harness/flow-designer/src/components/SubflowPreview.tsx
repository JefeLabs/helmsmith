import type { FlowDef } from '@helmsmith/flow-spec';
import type { LayoutMap } from '../layout-store.ts';
import { PreviewCanvas } from './FlowPreview.tsx';

/**
 * The translucent inset that appears under the canvas while a subflow
 * step is selected: the ACTUAL child flow (resolved by flowId from the
 * live catalog), rendered read-only with the same node cards and edge
 * styling as the main canvas. Unresolvable targets (and version pins,
 * which record but never drive resolution) get an explanatory note
 * instead of an empty band.
 */
export function SubflowPreview({
  flow,
  targetId,
  versionPin,
  layouts,
  onOpen,
}: {
  /** The resolved child flow, or undefined when the id has no match. */
  flow?: FlowDef;
  targetId: string;
  versionPin?: string;
  /** The designer's kept positions, of every flow. */
  layouts?: LayoutMap;
  /** Jump-through: make the child the ACTIVE flow (full editing) on the
   *  same designer surface. The flows sidebar remains the way back. */
  onOpen?: () => void;
}) {
  return (
    <div className="subflow-inset" data-testid="subflow-inset">
      <div className="subflow-inset-head">
        <span className="panel-title">subflow · {targetId}</span>
        {versionPin && (
          <span className="subflow-inset-note">
            pinned {versionPin} — resolution stays by flowId
          </span>
        )}
        <span className="subflow-inset-note" style={{ marginLeft: 'auto' }}>
          read-only preview
        </span>
        {flow && onOpen && (
          <button type="button" className="btn tiny" onClick={onOpen}>
            open {targetId} →
          </button>
        )}
      </div>
      {flow ? (
        <div className="subflow-inset-body">
          <PreviewCanvas flow={flow} layouts={layouts} still />
        </div>
      ) : (
        <div className="subflow-inset-empty">
          flow “{targetId}” is not in this catalog — nothing to preview
        </div>
      )}
    </div>
  );
}
