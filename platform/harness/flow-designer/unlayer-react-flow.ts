import type { Plugin } from 'vite';

/**
 * React Flow 13 wraps its stylesheet in `@layer xyflow` blocks. Any rule outside a layer beats
 * a layered one, so a host page's plain CSS reset would strip the canvas controls. Taking the
 * wrappers off restores the precedence embedders had with React Flow 12.
 */
export function unlayer(css: string): string {
  const [before = '', ...blocks] = css.split(/^@layer xyflow \{$/m);
  const rules = blocks.map((block) => block.trimEnd().replace(/\}$/, ''));
  const whole = rules.every((r) => r.split('{').length === r.split('}').length);
  if (blocks.length === 0 || !whole || rules.some((r) => r.includes('@layer')) || before.trim()) {
    throw new Error(
      "@xyflow/react's stylesheet is no longer only `@layer xyflow` blocks; revisit unlayer-react-flow.ts",
    );
  }
  return rules.join('');
}

export function unlayerReactFlow(): Plugin {
  return {
    name: 'unlayer-react-flow',
    transform: {
      order: 'pre',
      filter: { id: /@xyflow\/react\/dist\/style\.css/ },
      handler: (code) => ({ code: unlayer(code), map: null }),
    },
  };
}
