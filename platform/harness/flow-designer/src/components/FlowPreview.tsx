import type { FlowDef } from '@helmsmith/flow-spec';
import { type Node, ReactFlow } from '@xyflow/react';
import { useMemo } from 'react';
import { flowToGraph, NODE_HEIGHT, NODE_WIDTH } from '../graph-model.ts';
import { appliedLayout, type LayoutMap } from '../layout-store.ts';
import { decorateEdges, nodeTypes } from './Canvas.tsx';

/**
 * A flow drawn read-only, with the canvas's own node cards and edge
 * styling: no part of it can be changed. Without `still`, it can be moved
 * and zoomed; with it, it cannot. Kept positions are laid over the
 * computed layout, as on the canvas.
 *
 * This is the canvas alone, with no `.flow-designer` root: inside the
 * designer it takes the designer's theme. `FlowPreview` adds the root.
 */
export function PreviewCanvas({
  flow,
  layouts,
  still = false,
}: {
  flow: FlowDef;
  layouts?: LayoutMap;
  still?: boolean;
}) {
  const graph = useMemo(() => {
    const g = flowToGraph(flow);
    // Initial sizes let React Flow draw the cards before it has measured
    // them (and on a server); the cards keep their own size once drawn.
    const nodes: Node[] = appliedLayout(g.nodes, layouts?.[flow.id]).map((n) => ({
      ...n,
      initialWidth: NODE_WIDTH,
      initialHeight: NODE_HEIGHT,
    }));
    return { nodes, edges: decorateEdges(g.edges) };
  }, [flow, layouts]);

  // No ReactFlowProvider around it: ReactFlow then makes its own store
  // from these nodes at once, so they are drawn on the first render too.
  return (
    <ReactFlow
      nodes={graph.nodes}
      edges={graph.edges}
      nodeTypes={nodeTypes}
      fitView
      forceColorMode="light"
      minZoom={0.2}
      nodesDraggable={false}
      nodesConnectable={false}
      elementsSelectable={false}
      {...(still
        ? {
            panOnDrag: false,
            zoomOnScroll: false,
            zoomOnPinch: false,
            zoomOnDoubleClick: false,
            preventScrolling: false,
          }
        : {})}
    />
  );
}

/** A flow drawn read-only, for a host: it moves and zooms, and nothing can
 *  be changed. `still`: it does not move either. `theme` sets the same
 *  --flow-* properties the designer's `theme` prop does. It fills its
 *  container. */
export function FlowPreview({
  flow,
  layouts,
  still,
  theme,
}: {
  flow: FlowDef;
  layouts?: LayoutMap;
  still?: boolean;
  theme?: Readonly<Record<string, string>>;
}) {
  return (
    <div
      className="flow-designer flow-preview h-full"
      style={theme as React.CSSProperties | undefined}
    >
      <PreviewCanvas flow={flow} layouts={layouts} still={still} />
    </div>
  );
}
