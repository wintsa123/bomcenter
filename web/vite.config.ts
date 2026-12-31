import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  base: './',
  plugins: [react(), {
    name: 'occt-licenses',
    async generateBundle() {
      const { readFile } = await import('node:fs/promises');
      for (const fileName of ['license.occt-import-js.txt','license.occt.txt']) {
        this.emitFile({type:'asset',fileName,source:await readFile('node_modules/occt-import-js/dist/'+fileName)});
      }
    },
  }],
  server: {
    port: 5173,
    proxy: {
      '/api': 'http://127.0.0.1:8787',
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
});
