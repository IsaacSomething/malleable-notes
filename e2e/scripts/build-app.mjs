// Build the copy of the app the end-to-end tests run: its own target folder (so it never touches
// target/debug, which a running app locks) and its own identifier (so it runs next to your own
// copy instead of handing over to it, and keeps its own WebView2 data).
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const result = spawnSync(
  'cargo',
  ['build', '-p', 'malleable-notes', '--bin', 'malleable-notes', '--bin', 'malleable-notes-mcp'],
  {
    cwd: repo,
    stdio: 'inherit',
    env: {
      ...process.env,
      TAURI_CONFIG: JSON.stringify({ identifier: 'dev.malleablenotes.e2e' }),
      CARGO_TARGET_DIR: path.join(repo, 'target', 'e2e'),
    },
  },
);
process.exit(result.status ?? 1);
