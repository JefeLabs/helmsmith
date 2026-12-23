import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';
import { unlayerReactFlow } from './unlayer-react-flow.ts';

/**
 * Library build — the embeddable `<FlowDesigner>` (the app build in
 * vite.config.ts is the npx tool; both ship in one package). Only
 * react/react-dom stay external (peer deps): React Flow, dagre, and
 * flow-spec are bundled so a consumer's versions can never drift from
 * what the designer's validator expects.
 *
 * flow-spec is nonetheless a runtime `dependencies` entry: the emitted
 * lib.d.ts re-exports Catalog/FlowDef from it, so without the package
 * installed a consumer's `Catalog` silently degrades to `any` under
 * skipLibCheck. `workspace:*` publishes as an EXACT version, which
 * keeps those types pinned to the same flow-spec the bundle carries.
 *
 * React Flow 13 calls the React Compiler's runtime through the
 * `react-compiler-runtime` package, which is CommonJS and requires
 * `react` as it runs: bundled, that require is left for a host that has
 * none, and finds no React (or a second copy) where it does. React 19
 * ships the same runtime as `react/compiler-runtime`, so the build reads
 * that, and leaves it to the host's React like the rest.
 *
 * Tailwind runs HERE, so the
 * emitted stylesheet carries exactly the utilities the components use
 * — the reason raw-source imports could never work for consumers.
 */
export default defineConfig({
  plugins: [react(), tailwindcss(), unlayerReactFlow()],
  resolve: { alias: { 'react-compiler-runtime': 'react/compiler-runtime' } },
  build: {
    outDir: 'dist-lib',
    sourcemap: true,
    lib: {
      entry: 'src/lib.ts',
      formats: ['es'],
      fileName: 'flow-designer',
      cssFileName: 'styles',
    },
    rollupOptions: {
      external: [
        'react',
        'react-dom',
        'react/jsx-runtime',
        'react/compiler-runtime',
        'react-dom/client',
      ],
    },
  },
});
