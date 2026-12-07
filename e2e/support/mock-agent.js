// A stand-in for a command-line AI that speaks the Agent Client Protocol (JSON-RPC, one message per
// line, over stdin and stdout). The app starts it like it would start `npx claude-agent-acp`.
//
//   MOCK_AGENT_MODE  stubborn (default): a prompt never finishes and Stop is ignored.
//                    polite: a prompt never finishes by itself, but Stop ends it.
//                    editor: like polite, but first adds a file to the app (half-done.js).
//                    hang: says something on stderr and never answers at all (a start that is stuck).
//                    broken: says why on stderr and quits before answering (a start that fails).
//   MOCK_AGENT_PIDS  a file; one line of JSON is added to it for every start: the process ids of
//                    this agent and of the helper it starts.
//
// Like `npx`, it starts a helper process of its own, and it does not quit when its input closes,
// so only the app killing the whole group of processes can end it.
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const { spawn } = require('node:child_process');

const mode = process.env.MOCK_AGENT_MODE || 'stubborn';
if (mode === 'broken') {
  // Quit only once the line is out, so the app can show why.
  process.stderr.write('mock-agent: could not find its settings\n', () => process.exit(1));
  return;
}
if (mode === 'hang') process.stderr.write('mock-agent: downloading the agent\n');
const helper = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'ignore' });
if (process.env.MOCK_AGENT_PIDS) {
  fs.appendFileSync(process.env.MOCK_AGENT_PIDS, JSON.stringify([process.pid, helper.pid]) + '\n');
}
setInterval(() => {}, 1000); // stays alive after stdin closes

const send = (message) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
const sessionId = 'mock-session';
let pending = null; // the id of the prompt that is still running
let cwd = null; // the app's UI folder, from session/new

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  switch (msg.method) {
    case 'initialize':
      if (mode === 'hang') break; // never answers: the app is left waiting
      send({
        id: msg.id,
        result: { protocolVersion: 1, agentCapabilities: {}, agentInfo: { name: 'mock-agent', version: '0.0.0' } },
      });
      break;
    case 'session/new':
      cwd = msg.params.cwd;
      send({ id: msg.id, result: { sessionId } });
      break;
    case 'session/prompt':
      pending = msg.id;
      if (mode === 'editor') fs.writeFileSync(path.join(cwd, 'half-done.js'), '// half a change\n');
      send({
        method: 'session/update',
        params: { sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Working on it' } } },
      });
      break;
    case 'session/cancel':
      if ((mode === 'polite' || mode === 'editor') && pending !== null) {
        send({ id: pending, result: { stopReason: 'cancelled' } });
        pending = null;
      }
      break;
    default:
      if (msg.id !== undefined) send({ id: msg.id, error: { code: -32601, message: 'method not found' } });
  }
});
