import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

// React, xterm and the fonts come from the repository's node_modules.
export default defineConfig({
  root: import.meta.dirname,
  plugins: [react()],
  build: { outDir: 'dist', emptyOutDir: true, target: 'safari16' }
});
