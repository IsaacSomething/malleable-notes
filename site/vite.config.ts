import { defineConfig, loadEnv } from 'vite';
import { seo } from './seo/plugin.ts';

// Relative paths, so the built site works from any folder on any host.
export default defineConfig(({ mode }) => ({
  base: './',
  // SITE_* from .env files or the host's settings. Read here only, never sent to the page.
  plugins: [seo(loadEnv(mode, '.', 'SITE_'))],
}));
