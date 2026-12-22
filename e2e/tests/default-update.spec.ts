// After the app is updated, what changed in its default interface is brought into the interface the
// user has (src-tauri/src/snapshot/update.rs). Here the "earlier default" is this build's own with a
// line added to two stylesheets, written into the home folder, with its history, before the app starts.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { test, expect } from '@playwright/test';
import { App, REPO } from '../support/app';

const EARLIER = '/* the earlier default */\n';

/** The default interface this build carries (`include_dir!` of this folder), by path with `/`. */
function thisDefault(): Map<string, Buffer> {
  const root = path.join(REPO, 'default-ui');
  const files = new Map<string, Buffer>();
  const walk = (dir: string) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else files.set(path.relative(root, full).split(path.sep).join('/'), fs.readFileSync(full));
    }
  };
  walk(root);
  return files;
}

/** `paths::fingerprint`: for each path in order, its bytes, a zero, the text's length (u64, little end) and
 * the text, with CRLF read as LF. */
function fingerprint(files: Map<string, Buffer>): string {
  const hash = crypto.createHash('sha256');
  for (const name of [...files.keys()].sort()) {
    const text = Buffer.from(files.get(name)!.toString('latin1').replace(/\r\n/g, '\n'), 'latin1');
    const length = Buffer.alloc(8);
    length.writeBigUInt64LE(BigInt(text.length));
    hash.update(Buffer.from(name, 'utf8')).update(Buffer.from([0])).update(length).update(text);
  }
  return hash.digest('hex');
}

const lf = (text: string) => text.replace(/\r\n/g, '\n');

/** An interface installed from an earlier default, with `changes` made by the AI since. */
function installedEarlier(home: string, earlier: Map<string, Buffer>, changes: Record<string, string>) {
  const ui = path.join(home, 'ui');
  for (const [name, text] of earlier) {
    fs.mkdirSync(path.dirname(path.join(ui, name)), { recursive: true });
    fs.writeFileSync(path.join(ui, name), text);
  }
  fs.writeFileSync(path.join(ui, '.default-ui.json'), `${JSON.stringify({ release: '0.0.1', files: fingerprint(earlier) })}\n`);
  const git = (...args: string[]) =>
    execFileSync('git', ['-c', 'core.autocrlf=false', '-c', 'user.name=t', '-c', 'user.email=t@example.com', ...args], { cwd: ui, stdio: 'pipe' });
  git('init', '-q');
  git('add', '-A');
  git('commit', '-q', '-m', 'Initial baseline UI');
  for (const [name, text] of Object.entries(changes)) fs.writeFileSync(path.join(ui, name), text);
  if (Object.keys(changes).length) {
    git('add', '-A');
    git('commit', '-q', '-m', '[agent] A change of the AI');
  }
}

function earlierDefault(): { now: Map<string, Buffer>; earlier: Map<string, Buffer> } {
  const now = thisDefault();
  const earlier = new Map(now);
  for (const name of ['core/base.css', 'features/notes/notes.css']) earlier.set(name, Buffer.concat([Buffer.from(EARLIER), now.get(name)!]));
  return { now, earlier };
}

test.describe('Updating an interface to a newer default', () => {
  test('brings in what fits as one version, and leaves the rest to the AI in the panel', async () => {
    const { now, earlier } = earlierDefault();
    const notesCss = lf(now.get('features/notes/notes.css')!.toString());
    const app = await App.launch({
      seed: (home) => installedEarlier(home, earlier, { 'features/notes/notes.css': `/* changed by the AI */\n${notesCss}` }),
    });
    try {
      // The panel opens by itself, with the request in its box and not sent.
      const panel = await app.panel();
      await expect(panel.locator('#input')).toHaveValue(/updated to .*\(features\/notes\/notes\.css\).*Read UPDATE\.md/);
      await app.notesReady();
      await app.newestVersion('[update] Brought in the');

      // Untouched by the AI: now as this build has it.
      expect(lf(fs.readFileSync(app.uiFile('core/base.css'), 'utf8'))).toBe(lf(now.get('core/base.css')!.toString()));
      // Changed by the AI where the default changed it: left as the AI made it, and described.
      expect(fs.readFileSync(app.uiFile('features/notes/notes.css'), 'utf8')).toMatch(/^\/\* changed by the AI \*\//);
      const notes = fs.readFileSync(app.uiFile('UPDATE.md'), 'utf8');
      expect(notes).toContain('## features/notes/notes.css');
      expect(notes).toContain(`-${EARLIER.trim()}`);
      // From now on it follows this build's default.
      const stamp = JSON.parse(fs.readFileSync(app.uiFile('.default-ui.json'), 'utf8'));
      expect(stamp.files).toBe(fingerprint(now));
    } finally {
      await app.close();
    }
  });

  test('says nothing when everything fitted, and is not made again after an undo', async () => {
    const { now, earlier } = earlierDefault();
    const notesCss = 'features/notes/notes.css';
    // The interface, kept between two starts (each copy of the app gets a home of its own).
    const kept = fs.mkdtempSync(path.join(os.tmpdir(), 'mn-update-'));
    try {
      let app = await App.launch({ seed: (home) => installedEarlier(home, earlier, {}) });
      try {
        await app.notesReady();
        await app.newestVersion('[update] Brought in the');
        expect(lf(fs.readFileSync(app.uiFile(notesCss), 'utf8'))).toBe(lf(now.get(notesCss)!.toString()));
        expect(fs.existsSync(app.uiFile('UPDATE.md'))).toBe(false);
        expect(await app.dockWidth()).toBe(0); // the panel stayed shut

        await app.menu('ui.revert');
        await app.newestVersion('Initial baseline UI');
        fs.cpSync(app.uiFile('.'), kept, { recursive: true });
      } finally {
        await app.close();
      }

      app = await App.launch({ seed: (home) => fs.cpSync(kept, path.join(home, 'ui'), { recursive: true }) });
      try {
        await app.notesReady();
        const history = await app.invoke<Array<{ summary: string }>>('ui_history');
        expect(history[0].summary).toBe('Initial baseline UI');
        expect(fs.readFileSync(app.uiFile(notesCss))).toEqual(earlier.get(notesCss));
      } finally {
        await app.close();
      }
    } finally {
      fs.rmSync(kept, { recursive: true, force: true });
    }
  });
});
