import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [vue()],
  test: {
    environment: 'happy-dom',
    env: { TZ: 'UTC' },
    include: ['test/**/*.test.ts'],
    setupFiles: ['test/allowlist.ts'],
  },
})
