import type { Edge as SpecEdge } from '@helmsmith/flow-spec';
import type { Connection, OnEdgesChange, OnNodesChange } from '@xyflow/react';
import { Background, BackgroundVariant, Controls, MarkerType, ReactFlow } from '@xyflow/react';
import '@xyflow/react/dist/style.css';
import { useCallback, useMemo, useRef } from 'react';
import type { DesignerEdge, DesignerNode } from '../graph-model.ts';
import { StepNode } from './StepNode.tsx';

export const nodeTypes = { step: StepNode };

/** Chart line-work per edge kind — strokes come from the theming
 *  contract (styles.css), one token per edge type. */
function edgeStyle(edge: SpecEdge): {
  stroke: string;
  dash?: string;
  label: string;
  animated?: boolean;
} {
  switch (edge.type) {
    case 'sequence':
      return { stroke: 'var(--flow-edge-sequence)', label: '' };
    case 'conditional':
      return { stroke: 'var(--flow-edge-conditional)', dash: '7 4', label: 'if' };
    case 'error': {
      const on = edge.on && edge.on.length > 0 ? edge.on.join(',') : '✱';
      return { stroke: 'var(--flow-edge-error)', dash: '3 3', label: `err:${on}` };
    }
    case 'fallback':
      return { stroke: 'var(--flow-edge-fallback)', dash: '1 5', label: 'fallback' };
    case 'reject':
      return {
        stroke: 'var(--flow-edge-reject)',
        dash: '9 4',
        label: `reject ≤${edge.maxAttempts ?? 3}`,
        animated: true,
      };
  }
}

/** DesignerEdge[] → rendered edges with stroke/label/marker styling.
 *  Shared by the main canvas and the read-only subflow preview. */
export function decorateEdges(edges: DesignerEdge[]): DesignerEdge[] {
  return edges.map((e) => {
    const s = edgeStyle(e.data.edge);
    return {
      ...e,
      label: s.label || undefined,
      animated: s.animated ?? false,
      style: { stroke: s.stroke, strokeDasharray: s.dash, strokeWidth: 1.6 },
      labelStyle: { fill: s.stroke, fontFamily: 'IBM Plex Mono', fontSize: 10 },
      labelBgStyle: { fill: 'var(--flow-canvas-bg)', fillOpacity: 0.85 },
      markerEnd: { type: MarkerType.ArrowClosed, color: s.stroke, width: 16, height: 16 },
    };
  });
}

export function Canvas({
  nodes,
  edges,
  onNodes,
  onEdges,
  onSelect,
  onConnect,
  onRecordPoint,
  onDelete,
}: {
  nodes: DesignerNode[];
  edges: DesignerEdge[];
  /** What the canvas changed, as an update of the latest state: one click
   *  may change the steps and the connections in the same tick (selecting
   *  a connection drops a step's selection), and neither may undo the
   *  other. */
  onNodes: (update: (nodes: DesignerNode[]) => DesignerNode[]) => void;
  onEdges: (update: (edges: DesignerEdge[]) => DesignerEdge[]) => void;
  onSelect: (sel: { type: 'node' | 'edge'; id: string } | null) => void;
  onConnect: (connection: Connection) => void;
  /** History hook: called with the PRE-mutation state still current —
   *  once per drag (at drag-start). Selection churn never records. */
  onRecordPoint: () => void;
  /** Backspace or Delete on the selection, told once with all of it. */
  onDelete: (nodeIds: string[], edgeIds: string[]) => void;
}) {
  const dragActive = useRef(false);
  const rfEdges = useMemo(() => decorateEdges(edges), [edges]);

  const handleNodesChange = useCallback<OnNodesChange<DesignerNode>>(
    (changes) => {
      const moves = changes.getByType('position');
      const dragging = moves.some((c) => c.dragging === true);
      if (dragging && !dragActive.current) {
        dragActive.current = true;
        onRecordPoint(); // one entry per drag, at its start
      }
      if (moves.some((c) => c.dragging === false)) {
        dragActive.current = false;
      }
      onNodes((current) => changes.applyTo(current));
    },
    [onNodes, onRecordPoint],
  );
  const handleEdgesChange = useCallback<OnEdgesChange<DesignerEdge>>(
    (changes) => {
      onEdges((current) => changes.applyTo(current));
    },
    [onEdges],
  );

  return (
    <ReactFlow
      nodes={nodes}
      edges={rfEdges}
      nodeTypes={nodeTypes}
      onNodesChange={handleNodesChange}
      onEdgesChange={handleEdgesChange}
      onConnect={onConnect}
      // The canvas would report the steps and their connections as two
      // changes, each made from the graph before the other. The designer
      // removes both at once instead, and the canvas removes nothing.
      onBeforeDelete={async (removed) => {
        onDelete(
          removed.nodes.map((n) => n.id),
          removed.edges.map((e) => e.id),
        );
        return false;
      }}
      onNodeClick={(_ev, node) => onSelect({ type: 'node', id: node.id })}
      onEdgeClick={(_ev, edge) => onSelect({ type: 'edge', id: edge.id })}
      onPaneClick={() => onSelect(null)}
      fitView
      // The theming contract in styles.css is one fixed palette; v13 would follow the OS scheme.
      forceColorMode="light"
      proOptions={{ hideAttribution: false }}
      deleteKeyCode={['Backspace', 'Delete']}
    >
      <Background variant={BackgroundVariant.Lines} gap={28} color="#14223622" />
      <Background variant={BackgroundVariant.Dots} gap={112} size={1.5} color="#2c425e" />
      <Controls position="bottom-right" showInteractive={false} />
    </ReactFlow>
  );
}
