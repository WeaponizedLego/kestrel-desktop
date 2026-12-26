import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vite'

// The port matches devUrl in src-tauri/tauri.conf.json.
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  // The security policy only allows files, not fonts written inside the CSS.
  build: { assetsInlineLimit: 0 },
  server: { port: 5179, strictPort: true },
})
