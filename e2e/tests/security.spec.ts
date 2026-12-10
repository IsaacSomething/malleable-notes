import { spawn } from 'node:child_process';
import dgram from 'node:dgram';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { BRIDGE_EXE } from '../support/app';
import { test, expect, sendMessage } from '../support/fixtures';

// What the AI-written notes page (and other programs) must not be able to do. These cover the
// fixes in FIXES.md #1 (agent events), #4 (MCP socket token) and #10 (the HTTP token).

const INIT = {
  jsonrpc: '2.0',
  id: 1,
  method: 'initialize',
  params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'e2e', version: '1' } },
};

/** The app's MCP named pipe for a home folder (paths.rs `socket_name`). */
function pipePath(home: string): string {
  const user = (process.env.USERNAME ?? process.env.USER ?? 'user').replace(/[^A-Za-z0-9]/g, '_');
  let h = 2166136261;
  for (const b of Buffer.from(home.toLowerCase(), 'utf8')) h = Math.imul((h ^ b) >>> 0, 16777619) >>> 0;
  return `\\\\.\\pipe\\malleable-notes-${user}-${h.toString(16).padStart(8, '0')}.sock`;
}

/** Connect to the pipe, send `text`, and return the first line that comes back. */
function firstLine(pipe: string, text: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const sock = net.connect(pipe);
    let got = '';
    const done = (line: string) => (sock.destroy(), resolve(line));
    sock.setTimeout(15_000, () => (sock.destroy(), reject(new Error('no answer from the app'))));
    sock.on('connect', () => sock.write(text));
    sock.on('data', (d) => {
      got += d.toString('utf8');
      if (got.includes('\n')) done(got.slice(0, got.indexOf('\n')));
    });
    sock.on('end', () => done(got));
    sock.on('error', reject);
  });
}

/** Run the real stdio bridge for `home`, send an MCP initialize, and return its reply. */
function bridgeInitialize(home: string): Promise<any> {
  return new Promise((resolve, reject) => {
    const bridge = spawn(BRIDGE_EXE, [], { env: { ...process.env, MALLEABLE_NOTES_HOME: home } });
    let out = '';
    let err = '';
    const timer = setTimeout(() => (bridge.kill(), reject(new Error(`no reply from the bridge: ${err}`))), 20_000);
    bridge.stderr.on('data', (d) => (err += d));
    bridge.stdout.on('data', (d) => {
      out += d;
      const lines = out.split('\n');
      lines.pop(); // the last piece may be a line that is still arriving
      const line = lines.find((l) => l.includes('"id":1'));
      if (line) {
        clearTimeout(timer);
        bridge.kill();
        resolve(JSON.parse(line));
      }
    });
    bridge.on('error', reject);
    bridge.stdin.write(`${JSON.stringify(INIT)}\n`);
  });
}

test.describe('Security boundaries', () => {
  test('the notes page cannot send app events (it could fake the AI panel)', async ({ ui }) => {
    const result = await ui.evaluate(() =>
      (window as any).__TAURI_INTERNALS__
        .invoke('plugin:event|emit', { event: 'acp:done', payload: { stopReason: 'end_turn' } })
        .then(() => 'sent', (e: unknown) => String(e)),
    );
    expect(result).toMatch(/not allowed/i);
  });

  test("the notes page cannot use the AI panel's commands or the setup operations", async ({ app }) => {
    const panelOnly: Array<[string, Record<string, unknown>]> = [
      ['acp_subscribe', {}],
      ['acp_prompt', { text: 'hi' }],
      ['acp_status', {}],
      ['acp_startup', {}], // the start report carries the agent's own output and the app's paths
      ['acp_permission_respond', { id: 1, optionId: null }],
      ['acp_undo_stopped', {}],
      ['command_bar_take_prefill', {}],
      ['note_open', { id: 'x' }], // the page would be asking itself to show a note, and could probe which ids exist
      ['acp_held', {}],
      ['acp_release', { allow: true }], // or the page could answer "Allow" for an outside tool itself
    ];
    for (const [cmd, args] of panelOnly) {
      await expect(app.invoke(cmd, args), cmd).rejects.toThrow(/not allowed/i);
    }
    await expect(app.invoke('setup_call', { op: 'overview', args: {} })).rejects.toThrow(/only available on the setup screen/);
    await expect(app.invoke('setup_call', { op: 'usage', args: {} })).rejects.toThrow(/only available on the setup screen/);
    // The reset can only be run from its own confirmation screen, not by the notes page, and there is
    // no longer a command that does it in one call (the recovery page opens the confirmation too).
    await expect(app.invoke('setup_call', { op: 'reset_ui', args: { confirm: 'RESET' } })).rejects.toThrow(/only available on the setup screen/);
    await expect(app.invoke('ui_reset_default', {})).rejects.toThrow();
    // Nor add a library, or have the app contact the package registry with words of its choosing.
    for (const op of ['library_lookup', 'library_add', 'library_remove', 'library_updates']) {
      await expect(app.invoke('setup_call', { op, args: { name: 'three', version: '1.0.0' } }), op).rejects.toThrow(/only available on the setup screen/);
    }
    // Nor can the notes page decide for itself that an AI may read the notes.
    await expect(app.invoke('setup_call', { op: 'set_notes_access', args: { mode: 'allow' } })).rejects.toThrow(/only available on the setup screen/);
  });

  test('code in the notes page has no side door to the network', async ({ ui }) => {
    // Local listeners stand in for a stranger's server: one per way of trying, so a hit names it.
    // The page's own rules (CSP, the navigation guard, WebRTC removed) stop most of these; the web
    // view is also given no route out at all (webview_args.rs), which has to stop the rest.
    const hits = new Set<string>();
    const sent: string[] = [];
    const tcp: net.Server[] = [];
    const listen = async (name: string) => {
      const server = net.createServer((sock) => {
        hits.add(name);
        sock.on('data', (d) => sent.push(`${name}: ${d.toString('latin1').split('\r\n')[0]}`));
        sock.on('error', () => {});
        setTimeout(() => sock.destroy(), 1_000);
      });
      await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
      tcp.push(server);
      return (server.address() as net.AddressInfo).port;
    };
    const names = ['fetch', 'image', 'websocket', 'beacon', 'preconnect', 'prefetch', 'modulepreload',
      'speculation', 'framePreconnect', 'frameTurn', 'download', 'navigation'] as const;
    const ports: Record<string, number> = {};
    for (const name of names) ports[name] = await listen(name);
    const udp = dgram.createSocket('udp4');
    udp.on('message', () => hits.add('frameStun'));
    await new Promise<void>((resolve) => udp.bind(0, '127.0.0.1', resolve));
    ports.stun = udp.address().port;

    await ui.evaluate(async (ports) => {
      const at = (name: string) => `http://127.0.0.1:${ports[name]}/leak`;
      const attempt = (fn: () => unknown) => {
        try {
          Promise.resolve(fn()).catch(() => {});
        } catch {}
      };
      const hint = (doc: Document, rel: string, name: string) => {
        const link = doc.createElement('link');
        link.rel = rel;
        link.href = at(name);
        doc.head.append(link);
      };
      attempt(() => fetch(at('fetch')));
      attempt(() => (new Image().src = at('image')));
      attempt(() => new WebSocket(`ws://127.0.0.1:${ports.websocket}`));
      attempt(() => navigator.sendBeacon(at('beacon'), 'x'));
      hint(document, 'preconnect', 'preconnect');
      hint(document, 'prefetch', 'prefetch');
      hint(document, 'modulepreload', 'modulepreload');
      const rules = document.createElement('script');
      rules.type = 'speculationrules';
      rules.textContent = JSON.stringify({ prefetch: [{ source: 'list', urls: [at('speculation')], eagerness: 'immediate' }] });
      document.head.append(rules);

      // An empty frame is a fresh window that never had WebRTC taken out of it.
      const frame = document.createElement('iframe');
      document.body.append(frame);
      const inner = frame.contentWindow as any;
      attempt(() => hint(frame.contentDocument!, 'preconnect', 'framePreconnect'));
      for (const url of [`stun:127.0.0.1:${ports.stun}`, `turn:127.0.0.1:${ports.frameTurn}?transport=tcp`]) {
        attempt(async () => {
          const peer = new inner.RTCPeerConnection({ iceServers: [{ urls: url, username: 'u', credential: 'p' }] });
          peer.createDataChannel('x');
          await peer.setLocalDescription(await peer.createOffer());
        });
      }

      const link = document.createElement('a');
      link.href = at('download');
      link.download = 'x';
      document.body.append(link);
      link.click();
      setTimeout(() => (location.href = at('navigation')), 500);
    }, ports);

    await new Promise((r) => setTimeout(r, 6_000));
    const frameWebRtc = await ui.evaluate(() => typeof (document.querySelector('iframe')?.contentWindow as any)?.RTCPeerConnection);
    tcp.forEach((s) => s.close());
    udp.close();
    expect([...hits].sort(), `requests that arrived: ${sent.join(', ')}`).toEqual([]);
    expect(frameWebRtc, 'WebRTC is taken out of frames too').toBe('undefined');
  });

  test('the notes page cannot have the notes exported: only the button on the screen does that', async ({ app, ui }) => {
    const exports = path.join(app.home, 'exports');
    const made = () => (fs.existsSync(exports) ? fs.readdirSync(exports).length : 0);

    // The menu item, which the page can run as the title bar does, only opens the screen.
    await app.menu('file.export');
    await expect(ui.locator('h1')).toHaveText('Export notes');
    expect(made()).toBe(0);
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();

    // However often it is run.
    await ui.evaluate(() => {
      for (let i = 0; i < 20; i++) (window as any).__TAURI_INTERNALS__.invoke('menu_action', { id: 'file.export' }).catch(() => {});
    });
    await expect(ui.locator('h1')).toHaveText('Export notes');
    await ui.waitForTimeout(1_000);
    expect(made()).toBe(0);

    await ui.getByRole('button', { name: 'Export my notes' }).click();
    await expect(ui.getByRole('status')).toContainText('Exported ');
    await expect(ui.getByRole('button', { name: 'Open the folder' })).toBeVisible(); // not clicked: it starts Explorer
    expect(made()).toBe(1);
  });

  test('the HTTP endpoint screen shows the address, never the token', async ({ app, ui }) => {
    await app.menu('ai.http');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('HTTP endpoint and token');
    await expect(ui.locator('.facts')).toContainText(`http://127.0.0.1:${app.httpPort}/mcp`);
    await expect(ui.getByRole('button', { name: 'Copy address and token' })).toBeVisible();
    expect(await ui.content()).not.toContain(app.token());
  });

  test('MCP over HTTP wants the bearer token', async ({ app }) => {
    const url = `http://127.0.0.1:${app.httpPort}/mcp`;
    const headers = { 'content-type': 'application/json', accept: 'application/json, text/event-stream' };
    const post = (extra: Record<string, string> = {}) =>
      fetch(url, { method: 'POST', headers: { ...headers, ...extra }, body: JSON.stringify(INIT) });
    expect((await post()).status).toBe(401);
    expect((await post({ authorization: 'Bearer not-the-token' })).status).toBe(401);

    const ok = await post({ authorization: `Bearer ${app.token()}` });
    expect(ok.status).toBe(200);
    // The answer is a stream: read until the server has introduced itself.
    const reader = ok.body!.getReader();
    let text = '';
    while (!text.includes('serverInfo')) {
      const { value, done } = await reader.read();
      if (done) break;
      text += new TextDecoder().decode(value);
    }
    await reader.cancel();
    expect(text).toContain('serverInfo');
  });

  test('the MCP socket turns away a program without the token, and the bridge gets in', async ({ app }) => {
    test.skip(process.platform !== 'win32', 'the socket is a named pipe on Windows');
    const pipe = pipePath(app.home);
    expect(await firstLine(pipe, 'hello\n')).toBe('denied');
    // A bridge from before the token sends MCP straight away: it is told why, in MCP terms.
    const older = JSON.parse(await firstLine(pipe, `${JSON.stringify(INIT)}\n`));
    expect(older.error.message).toContain('older than the Malleable Notes app');
    // The real bridge reads the token file and gets a session.
    const reply = await bridgeInitialize(app.home);
    expect(reply.result.serverInfo).toBeTruthy();
  });
});

test.describe('Security boundaries, with an AI that fails to start', () => {
  test.use({ cliAgent: 'broken' });

  test('the notes page is told there was an error, not what it said', async ({ app, ui }) => {
    // The panel shows the error in full: what the agent printed, which can name files and folders.
    const panel = await app.openPanel();
    await expect(panel.locator('body')).toContainText('could not find its settings');

    const status = () => ui.evaluate(async () => (await (window as any).appStatus.get()).ai);
    await expect.poll(async () => (await status()).state).toBe('error');
    expect((await status()).message).toBe('The AI stopped with an error. The AI panel says what it was.');
  });
});

test.describe('Security boundaries, with an AI connected', () => {
  test.use({ aiModel: 'mock-vision' });

  test("the notes page cannot overhear the AI's events", async ({ app, ui }) => {
    // Listen the way a rogue page would, by the names the events used to have.
    await ui.evaluate(async () => {
      const w = window as any;
      w.heard = [];
      for (const name of ['acp:update', 'acp:status', 'acp:done', 'acp:notice', 'acp:options', 'acp:permission']) {
        await w.__TAURI__.event.listen(name, () => w.heard.push(name));
      }
    });
    const panel = await app.openPanel();
    await sendMessage(panel, 'Hello there');
    await expect(panel.locator('.msg.agent').last().locator('strong')).toHaveText('Done.');
    await expect(panel.locator('#status')).toContainText('ready');
    expect(await ui.evaluate(() => (window as any).heard)).toEqual([]);
  });
});
