// A stand-in for an Ollama server, so the AI panel can be tested without a real model. It lists
// the models it was given (with or without the "vision" capability) and answers `/api/chat` with
// whatever the test scripts: streamed text, or a tool call for the app's own tools. Every chat
// request is kept, so tests can check what the app sent (images, history).
import http from 'node:http';
import type { AddressInfo } from 'node:net';

export interface MockModel {
  name: string;
  vision?: boolean;
}

export interface ChatMessage {
  role: string;
  content: string;
  images?: string[];
  tool_calls?: unknown[];
  tool_name?: string;
}

export interface ChatRequest {
  model: string;
  messages: ChatMessage[];
  /** False when the app is only testing the connection: one reply, in one piece. */
  stream?: boolean;
}

export type MockReply = { text: string } | { toolCall: { name: string; arguments: Record<string, unknown> } };

/** The reply when a test sets none: a short Markdown answer. */
export const DEFAULT_REPLY = '**Done.** Here is what I did:\n\n- one thing\n- another thing\n\nSee `index.html`.';

export class MockOllama {
  readonly requests: ChatRequest[] = [];
  /** Make the model list slow, to watch the panel while the AI is starting. */
  tagsDelayMs = 0;
  /** Make answers slow, to act while the app is waiting for one. */
  chatDelayMs = 0;
  /** What to answer a chat request with. */
  reply: (req: ChatRequest) => MockReply = () => ({ text: DEFAULT_REPLY });
  private server?: http.Server;

  constructor(readonly models: MockModel[]) {}

  get baseUrl(): string {
    return `http://127.0.0.1:${(this.server!.address() as AddressInfo).port}`;
  }

  async start(): Promise<void> {
    this.server = http.createServer((req, res) => this.handle(req, res).catch(() => res.destroy()));
    await new Promise<void>((resolve) => this.server!.listen(0, '127.0.0.1', resolve));
  }

  async stop(): Promise<void> {
    this.server?.closeAllConnections();
    await new Promise((r) => this.server?.close(r));
  }

  /** The last chat request's newest user message. */
  lastUserMessage(): ChatMessage | undefined {
    return this.requests.at(-1)?.messages.filter((m) => m.role === 'user').at(-1);
  }

  private async handle(req: http.IncomingMessage, res: http.ServerResponse) {
    const body = await readBody(req);
    const json = (status: number, value: unknown) => {
      res.writeHead(status, { 'content-type': 'application/json' });
      res.end(JSON.stringify(value));
    };
    if (req.method === 'GET' && req.url === '/api/tags') {
      if (this.tagsDelayMs) await new Promise((r) => setTimeout(r, this.tagsDelayMs));
      return json(200, { models: this.models.map((m) => ({ name: m.name, model: m.name })) });
    }
    if (req.method === 'POST' && req.url === '/api/show') {
      const model = this.models.find((m) => m.name === JSON.parse(body).model);
      if (!model) return json(404, { error: 'model not found' });
      return json(200, { capabilities: ['completion', 'tools', ...(model.vision ? ['vision'] : [])] });
    }
    if (req.method === 'POST' && req.url === '/api/chat') {
      const request = JSON.parse(body) as ChatRequest;
      this.requests.push(request);
      if (this.chatDelayMs) await new Promise((r) => setTimeout(r, this.chatDelayMs));
      if (request.stream === false) return json(200, { model: request.model, message: { role: 'assistant', content: 'ready' }, done: true });
      const reply = this.reply(request);
      res.writeHead(200, { 'content-type': 'application/x-ndjson' });
      const line = (v: unknown) => res.write(`${JSON.stringify(v)}\n`);
      if ('toolCall' in reply) {
        line({ model: request.model, message: { role: 'assistant', content: '', tool_calls: [{ function: reply.toolCall }] }, done: false });
      } else {
        // In a few pieces, the way a real model streams.
        const size = Math.ceil(reply.text.length / 3);
        for (let i = 0; i < reply.text.length; i += size) {
          line({ model: request.model, message: { role: 'assistant', content: reply.text.slice(i, i + size) }, done: false });
          await new Promise((r) => setTimeout(r, 40));
        }
      }
      line({ model: request.model, message: { role: 'assistant', content: '' }, done: true, done_reason: 'stop' });
      return res.end();
    }
    json(404, { error: `not mocked: ${req.method} ${req.url}` });
  }
}

function readBody(req: http.IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    let data = '';
    req.setEncoding('utf8');
    req.on('data', (chunk) => (data += chunk));
    req.on('end', () => resolve(data));
    req.on('error', reject);
  });
}
