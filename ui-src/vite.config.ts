import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { viteSingleFile } from 'vite-plugin-singlefile';
import { fileURLToPath } from 'node:url';

// One self-contained file (no external URLs) embedded into phase.exe via include_str!.
export default defineConfig({
  plugins: [svelte(), viteSingleFile({ removeViteModuleLoader: true })],
  build: {
    outDir: process.env.PHASE_UI_OUT || fileURLToPath(new URL('../ui', import.meta.url)),
    emptyOutDir: false,
    target: 'chrome110',
    cssCodeSplit: false,
    assetsInlineLimit: 100_000_000,
    reportCompressedSize: false,
    minify: 'esbuild',
  },
  server: { port: 5178 },
});
