// A stand-in for the npm registry with one package, `mini`: an ES module split over two files, as
// three.js is. The app is pointed at it with MALLEABLE_NOTES_REGISTRY (debug builds only).
import { createHash } from 'node:crypto';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import zlib from 'node:zlib';

/** One file of a tar archive. */
function tarEntry(name: string, text: string): Buffer {
  const body = Buffer.from(text);
  const header = Buffer.alloc(512);
  header.write(name, 0);
  header.write('0000644\0', 100);
  header.write('0000000\0', 108);
  header.write('0000000\0', 116);
  header.write(body.length.toString(8).padStart(11, '0') + '\0', 124);
  header.write('00000000000\0', 136);
  header.write('        ', 148); // the checksum counts itself as spaces
  header.write('0', 156);
  header.write('ustar\0' + '00', 257);
  const sum = header.reduce((total, byte) => total + byte, 0);
  header.write(sum.toString(8).padStart(6, '0') + '\0 ', 148);
  return Buffer.concat([header, body, Buffer.alloc((512 - (body.length % 512)) % 512)]);
}

function tarball(version: string): Buffer {
  const files: Record<string, string> = {
    'package.json': JSON.stringify({ name: 'mini', version, license: 'MIT', module: './mini.js' }),
    'mini.js': "export { answer } from './core.js';\n",
    'core.js': `export const answer = 'from ${version}';\n`,
  };
  const entries = Object.entries(files).map(([name, text]) => tarEntry(`package/${name}`, text));
  return zlib.gzipSync(Buffer.concat([...entries, Buffer.alloc(1024)]));
}

export class MockRegistry {
  /** The newest version of `mini`. */
  latest = '1.0.0';
  /** Every request, as `METHOD /path`. */
  readonly requests: string[] = [];
  url = '';
  private server = http.createServer((req, res) => {
    this.requests.push(`${req.method} ${req.url}`);
    const send = (value: unknown) => res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    const download = /^\/mini\/-\/mini-([\d.]+)\.tgz$/.exec(req.url!);
    if (download) return res.writeHead(200).end(tarball(download[1]));
    if (req.url === '/mini/latest') return send(this.manifest(this.latest));
    if (req.url === '/mini') {
      return send({
        'dist-tags': { latest: this.latest },
        versions: { [this.latest]: this.manifest(this.latest) },
        time: { created: '2019-01-01T00:00:00Z', [this.latest]: '2026-01-01T00:00:00Z' },
      });
    }
    if (req.url === '/downloads/point/last-week/mini') return send({ downloads: 12 });
    if (req.url === '/-/npm/v1/security/advisories/bulk') {
      let body = '';
      req.on('data', (d) => (body += d));
      // Only the first version has a known problem.
      req.on('end', () =>
        send(JSON.parse(body).mini?.[0] === '1.0.0' ? { mini: [{ title: 'Something wrong in mini', severity: 'high', url: '' }] } : {}),
      );
      return;
    }
    res.writeHead(404).end('{}');
  });

  private manifest(version: string) {
    const bytes = tarball(version);
    return {
      version,
      description: 'A very small library',
      license: 'MIT',
      _npmUser: { name: 'someone' },
      dist: {
        tarball: `${this.url}/mini/-/mini-${version}.tgz`,
        integrity: 'sha512-' + createHash('sha512').update(bytes).digest('base64'),
      },
    };
  }

  async start(): Promise<void> {
    await new Promise<void>((resolve) => this.server.listen(0, '127.0.0.1', resolve));
    this.url = `http://127.0.0.1:${(this.server.address() as AddressInfo).port}`;
  }

  async stop(): Promise<void> {
    this.server.closeAllConnections();
    await new Promise((resolve) => this.server.close(resolve));
  }
}
