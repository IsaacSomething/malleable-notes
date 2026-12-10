// Start one copy of the real app for a test and attach Playwright to its windows.
//
// Every copy gets a fresh temporary folder holding its home (notes, UI, config) and its WebView2
// profile, so tests never see each other's data and never touch the user's own. The app is told to
// open WebView2's DevTools Protocol on a free port, and Playwright connects there: the notes page
// (`http://ui.localhost/…`, or the bundled setup screens that replace it in the same web view) and
// the AI panel (`http://tauri.localhost/command-bar.html`, a second web view) show up as pages.
import { expect, chromium, type Browser, type BrowserContext, type Page } from '@playwright/test';
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

export const REPO = path.resolve(__dirname, '..', '..');
const BIN = path.join(REPO, 'target', 'e2e', 'debug');
const EXE = process.platform === 'win32' ? '.exe' : '';
export const APP_EXE = path.join(BIN, `malleable-notes${EXE}`);
export const BRIDGE_EXE = path.join(BIN, `malleable-notes-mcp${EXE}`);

export interface AppOptions {
  /** Start on the first-run welcome screens instead of the notes. */
  firstRun?: boolean;
  /** Connect an Ollama-style API at `baseUrl` (the tests' mock) using `model`. */
  ai?: { baseUrl: string; model: string; label?: string };
  /** Connect a command-line AI instead: `support/mock-agent.js`, run by node. */
  cliAgent?: { mode: 'stubborn' | 'polite' | 'editor' | 'asker' | 'hang' | 'broken' };
  /** What the user chose under "Your notes" (left out: ask). */
  notesAccess?: 'allow' | 'deny';
  /** Extra environment variables for the app. */
  env?: Record<string, string>;
  /** Extra command-line arguments for the web view (for example a fake microphone). */
  browserArgs?: string;
  /** Use this text as `config.toml` instead of one made from the options above. For a broken one:
   * the app is then expected to open on a setup screen. */
  config?: string;
  /** Put files in the home folder before the app starts. */
  seed?: (home: string) => void;
  /** The app is expected to open on a setup screen, not on the notes. */
  opensSetup?: boolean;
}

export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address() as net.AddressInfo;
      server.close(() => resolve(port));
    });
  });
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function configToml(options: AppOptions, httpPort: number, pidFile: string): string {
  const access = options.notesAccess ? [`notes_access = "${options.notesAccess}"`] : [];
  const lines = [`welcome_done = ${!options.firstRun}`, ...access, '', '[mcp]', 'http_enabled = true', `http_port = ${httpPort}`, ''];
  if (options.cliAgent) {
    // JSON strings are valid TOML strings, and keep the backslashes of Windows paths intact.
    const q = JSON.stringify;
    const script = path.join(__dirname, 'mock-agent.js');
    lines.push(
      '[agent]',
      'preset = "mock-cli"',
      '',
      '[agent.presets.mock-cli]',
      // On Windows the way `npx` does it: through cmd.exe, which does not end what it started
      // when it is ended. (Node does, so a node program starting another would hide the problem.)
      `command = ${q(process.platform === 'win32' ? 'cmd' : 'node')}`,
      `args = [${(process.platform === 'win32' ? ['/c', 'node', script] : [script]).map((a) => q(a)).join(', ')}]`,
      '',
      '[agent.presets.mock-cli.env]',
      `MOCK_AGENT_MODE = ${q(options.cliAgent.mode)}`,
      `MOCK_AGENT_PIDS = ${q(pidFile)}`,
      '',
    );
  } else if (options.ai) {
    lines.push(
      '[agent]',
      'preset = "mock"',
      '',
      '[agent.apis.mock]',
      `label = "${options.ai.label ?? 'Mock AI'}"`,
      `base_url = "${options.ai.baseUrl}"`,
      `model = "${options.ai.model}"`,
      'protocol = "ollama"',
      '',
    );
  }
  return lines.join('\n');
}

const isPanel = (p: Page) => p.url().includes('/command-bar.html');
const isMain = (p: Page) => /^http:\/\/(ui|tauri)\.localhost\//.test(p.url()) && !isPanel(p) && !p.url().includes('/link.html');

export class App {
  private constructor(
    /** The temporary folder: `home/`, `webview2/` and `app.log`. */
    readonly dir: string,
    readonly home: string,
    readonly proc: ChildProcess,
    readonly browser: Browser,
    readonly context: BrowserContext,
    readonly httpPort: number,
  ) {}

  static async launch(options: AppOptions = {}): Promise<App> {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mn-e2e-'));
    const home = path.join(dir, 'home');
    fs.mkdirSync(home);
    const httpPort = await freePort();
    const cdpPort = await freePort();
    fs.writeFileSync(path.join(home, 'config.toml'), options.config ?? configToml(options, httpPort, path.join(dir, 'agent-pids.txt')));
    options.seed?.(home);
    const logPath = path.join(dir, 'app.log');
    const log = fs.openSync(logPath, 'w');
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      ...options.env,
      MALLEABLE_NOTES_HOME: home,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${cdpPort} ${options.browserArgs ?? ''}`.trim(),
      WEBVIEW2_USER_DATA_FOLDER: path.join(dir, 'webview2'),
      RUST_LOG: 'info',
    };
    // Some terminals set this (Claude Code's does). A user's desktop doesn't, so the app must not
    // inherit it: it changes where Windows looks for programs (see agent-process.spec.ts).
    for (const name of Object.keys(env)) if (name.toLowerCase() === 'nodefaultcurrentdirectoryinexepath') delete env[name];
    const proc = spawn(APP_EXE, [], { env, stdio: ['ignore', log, log] });
    fs.closeSync(log);

    // Wait for WebView2 to open its DevTools port, then attach.
    const deadline = Date.now() + 45_000;
    let browser: Browser | undefined;
    while (!browser) {
      if (proc.exitCode !== null) throw new Error(`The app exited with code ${proc.exitCode}. Its log: ${logPath}`);
      try {
        browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 5_000 });
      } catch (err) {
        if (Date.now() > deadline) {
          killTree(proc);
          throw new Error(`Could not attach to the app's web view (${err}). Its log: ${logPath}`);
        }
        await sleep(250);
      }
    }
    const context = browser.contexts()[0];
    const app = new App(dir, home, proc, browser, context, httpPort);
    await expect.poll(() => context.pages().some(isMain), { timeout: 30_000, message: 'the main window to load' }).toBe(true);
    const main = app.main();
    await main.waitForLoadState('domcontentloaded');
    if (options.firstRun || options.opensSetup || options.config !== undefined) await expect(main).toHaveURL(/onboarding\.html/);
    else await app.notesReady();
    return app;
  }

  /** The main window's page: the notes UI, or the setup screens that take its place. */
  main(): Page {
    const page = this.context.pages().find(isMain);
    if (!page) throw new Error('The main window has no page');
    return page;
  }

  /** The AI panel's page, once the panel has been opened at least once. */
  async panel(): Promise<Page> {
    await expect.poll(() => this.context.pages().some(isPanel), { timeout: 20_000, message: 'the AI panel to load' }).toBe(true);
    const panel = this.context.pages().find(isPanel)!;
    await panel.waitForLoadState('domcontentloaded');
    await expect(panel.locator('#input')).toBeVisible();
    return panel;
  }

  /** Open the AI panel with Ctrl+K from the notes page, and wait until it is there. */
  async openPanel(): Promise<Page> {
    await this.main().keyboard.press('Control+k');
    const panel = await this.panel();
    await this.panelSettled(true);
    return panel;
  }

  /** Wait until the panel has finished sliding open (or closed): its width stops changing. */
  async panelSettled(open: boolean): Promise<void> {
    let last = -1;
    await expect
      .poll(
        async () => {
          const now = await this.dockWidth();
          const settled = now === last && (open ? now > 0 : now === 0);
          last = now;
          return settled;
        },
        { intervals: [100], timeout: 15_000, message: `the AI panel to finish ${open ? 'opening' : 'closing'}` },
      )
      .toBe(true);
  }

  /** Wait until the newest version of the UI has a summary starting with `prefix` (`[manual]`, `[agent]`, …). */
  async newestVersion(prefix: string): Promise<void> {
    await expect
      .poll(async () => (await this.invoke<Array<{ summary: string }>>('ui_history'))[0]?.summary ?? '', {
        message: `a ${prefix} version of the UI`,
      })
      .toMatch(new RegExp(`^${prefix.replace(/[[\]]/g, '\\$&')}`));
  }

  /** Wait until the notes UI has started (Alpine has built the notes feature). */
  async notesReady(): Promise<void> {
    const main = this.main();
    await expect(main).toHaveURL(/ui\.localhost/);
    await expect(main.locator('.notes')).toBeVisible();
  }

  /** Call one of the app's commands from the notes page, as the page's own code could. */
  invoke<T = unknown>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    return this.main().evaluate(
      ([c, a]) => (window as any).__TAURI_INTERNALS__.invoke(c, a),
      [cmd, args] as const,
    ) as Promise<T>;
  }

  /** How many pixels the AI panel covers on the notes page (0 while it is closed). */
  dockWidth(): Promise<number> {
    return this.invoke<number>('dock_width');
  }

  /** Reload the notes UI (the app's own Reload UI) and wait for it to start again. */
  async reloadUi(): Promise<void> {
    const main = this.main();
    const loaded = main.waitForEvent('load');
    await this.invoke('ui_reload').catch(() => {}); // the page goes away under the call
    await loaded;
    await this.notesReady();
  }

  /** Run a menu item by id, as the title bar does (`file.export`, `ui.theme:dark`, `help.about`, …). */
  async menu(id: string): Promise<void> {
    await this.invoke('menu_action', { id }).catch(() => {}); // some items navigate away
  }

  /** The bearer token both MCP transports want. */
  token(): string {
    return fs.readFileSync(path.join(this.home, 'mcp-token'), 'utf8').trim();
  }

  /** The process ids of every start of the mock command-line AI: `[agent, helper]` for each. */
  agentPids(): number[][] {
    try {
      const text = fs.readFileSync(path.join(this.dir, 'agent-pids.txt'), 'utf8');
      return text.split('\n').filter(Boolean).map((line) => JSON.parse(line));
    } catch {
      return [];
    }
  }

  uiFile(rel: string): string {
    return path.join(this.home, 'ui', rel);
  }

  async close(): Promise<void> {
    await this.browser.close().catch(() => {});
    killTree(this.proc);
    // A mock AI the app failed to stop must not outlive the test.
    for (const pid of this.agentPids().flat()) if (isRunning(pid)) killPid(pid);
    if (this.proc.exitCode === null) await new Promise((r) => this.proc.once('exit', r));
    // WebView2 lets go of its profile a moment after the app has gone.
    for (let i = 0; i < 20; i++) {
      try {
        fs.rmSync(this.dir, { recursive: true, force: true });
        return;
      } catch {
        await sleep(250);
      }
    }
  }
}

/** Whether a process with this id is still running. */
export function isRunning(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return (err as NodeJS.ErrnoException).code === 'EPERM';
  }
}

function killPid(pid: number) {
  try {
    process.kill(pid, 'SIGKILL');
  } catch {}
}

/** End the app and its WebView2 processes (only this process tree, by its id). */
function killTree(proc: ChildProcess) {
  if (proc.exitCode !== null || !proc.pid) return;
  if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(proc.pid), '/T', '/F'], { stdio: 'ignore' });
  else proc.kill('SIGKILL');
}
