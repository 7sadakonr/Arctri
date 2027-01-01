// The page of the Tauri app: the renderer and the preload of the Electron app, with `electron` answered by a shim.
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';

const root = fileURLToPath(new URL('.', import.meta.url));
const posix = (path: string) => path.replace(/\\/g, '/');
const preload = posix(resolve(root, 'src/preload/index.ts'));
const entry = posix(resolve(root, 'src/renderer/main.tsx'));

/** Electron runs the preload before the page; here it is the page's first import. `process` only exists in Electron. */
const preloadFirst: Plugin = {
  name: 'arctri-preload',
  enforce: 'pre',
  transform(code, id) {
    if (posix(id) === entry) return `import ${JSON.stringify(preload)};\n${code}`;
    if (posix(id) === preload) return code.replace('process.platform', 'window.__ARCTRI_PLATFORM__');
    return undefined;
  }
};

export default defineConfig({
  root: resolve(root, 'src/renderer'),
  resolve: {
    alias: {
      electron: resolve(root, 'src/tauri-shim/electron.ts'),
      '@shared': resolve(root, 'src/shared'),
      '@': resolve(root, 'src/renderer')
    }
  },
  plugins: [preloadFirst, react(), tailwindcss()],
  build: { outDir: resolve(root, 'out/tauri'), emptyOutDir: true, target: 'safari16' }
});
