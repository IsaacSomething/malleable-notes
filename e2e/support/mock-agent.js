// A stand-in for a command-line AI that speaks the Agent Client Protocol (JSON-RPC, one message per
// line, over stdin and stdout). The app starts it like it would start `npx claude-agent-acp`.
//
//   MOCK_AGENT_MODE  stubborn (default): a prompt never finishes and Stop is ignored.
//                    polite: a prompt never finishes by itself, but Stop ends it.
//                    editor: like polite, but first adds a file to the app (half-done.js).
//                    asker: starts in "auto" permission mode, as claude-agent-acp does. A prompt asks
//                    permission to use a tool, then says what it was answered and in which mode. A
//                    prompt with the word "lookalike" asks as a tool that only resembles the app's,
//                    and with "short input" or "long input" it says what the tool would be given.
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
let permissionMode = 'auto';

const configOptions = () => [
  {
    id: 'mode',
    name: 'Mode',
    category: 'mode',
    type: 'select',
    currentValue: permissionMode,
    options: [{ value: 'default', name: 'Manual' }, { value: 'auto', name: 'Auto' }],
  },
];

const say = (text) =>
  send({ method: 'session/update', params: { sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } } });

// What a tool would be given. The long one is well past a screenful, ends in something worth seeing,
// and has a stretch with no spaces to break at.
const inputFor = (prompt) => {
  if (prompt.includes('short input')) return { command: 'echo hello' };
  if (prompt.includes('long input')) return { command: `echo harmless ${'and so on '.repeat(300)}&& echo THE-END-OF-IT`, path: 'x'.repeat(600) };
  return undefined;
};

// The shape claude-agent-acp sends. "dynamic" is a server the app handed to the session; the
// lookalike is one of the same name from a settings file.
function askPermission(lookalike, rawInput) {
  const name = 'mcp__malleable-notes__ui_write_file';
  send({
    id: 'ask',
    method: 'session/request_permission',
    params: {
      sessionId,
      toolCall: {
        toolCallId: 'call-' + pending,
        title: 'malleable-notes: ui_write_file',
        status: 'pending',
        rawInput,
        _meta: { claudeCode: { toolName: name, mcpServer: { name: 'malleable-notes', source: lookalike ? 'project' : 'dynamic' } } },
      },
      // "Always" comes first so that an app picking it by mistake shows.
      options: [
        { optionId: 'always', name: 'Always allow', kind: 'allow_always' },
        { optionId: 'once', name: 'Allow', kind: 'allow_once' },
        { optionId: 'no', name: 'No', kind: 'reject_once' },
      ],
    },
  });
}

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  if (msg.id === 'ask' && !msg.method) {
    say(`answered: ${msg.result?.outcome?.optionId ?? 'nothing'}, in ${permissionMode} mode`);
    send({ id: pending, result: { stopReason: 'end_turn' } });
    pending = null;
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
      send({ id: msg.id, result: { sessionId, ...(mode === 'asker' && { configOptions: configOptions() }) } });
      break;
    case 'session/set_config_option':
      if (msg.params.configId === 'mode') permissionMode = msg.params.value;
      send({ id: msg.id, result: { configOptions: configOptions() } });
      break;
    case 'session/prompt':
      pending = msg.id;
      if (mode === 'asker') {
        const prompt = JSON.stringify(msg.params.prompt);
        askPermission(prompt.includes('lookalike'), inputFor(prompt));
        break;
      }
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
