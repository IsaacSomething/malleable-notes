// The Voice part of AI, Local Models: a speech-to-text model (Whisper) on this computer, which the
// notes interface can use through `notesApi.transcribe` (see voice.rs). It looks for faster-whisper,
// takes a Whisper server or any program as well, tries what is chosen on a second of silence and saves
// it only if that worked, the way connecting an AI does. Plain DOM code, like ai-connect.js, and
// whatever comes from outside (a message from a program, a model name) is only ever inserted as text.
//
// `VoiceConnect.create({ call, copyText })` gives `{ view, load }`: show `view` and call `load()`
// when the screen opens and when the user asks to check again.
(() => {
  const { h, btn, linkBtn, twiceBtn, toast, setStatus } = window.AiConnect;

  // The models faster-whisper offers, as the screen suggests them: the name, who it suits, the size to
  // download (from huggingface.co, December 2026). The helper reports which are already on this
  // computer (faster_whisper_helper.py has the same names). Newer ones will come: change them there and here.
  const MODELS = [
    ['tiny', 'Quickest, and rough with accents and noise', '75 MB'],
    ['base', 'Quick, fine for clear speech', '145 MB'],
    ['small', 'A good place to start', '480 MB'],
    ['medium', 'More accurate, but slow on a computer with no graphics card', '1.5 GB'],
    ['large-v3-turbo', 'Nearly as accurate as the largest, and much quicker', '1.6 GB'],
    ['large-v3', 'The most accurate. Wants a strong graphics card', '3 GB'],
  ];
  const DEFAULT_MODEL = 'small';
  const SERVER_ADDRESS = 'http://127.0.0.1:8000';

  // What to run once, in a terminal, to fetch a model (the same sentence as voice.rs `download_command`).
  const downloadCommand = (python, model) => `${python} -c "from faster_whisper import download_model; print(download_model('${model}'))"`;

  /** Split an argument string on spaces, keeping "quoted parts" together. */
  const splitArgs = (text) => [...text.matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]);

  const badge = (kind, text) => h('span', { class: `badge ${kind}` }, text);
  const panel = (title, mark, ...content) =>
    h('div', { class: 'panel found' }, h('div', { class: 'row' }, h('div', { class: 'grow' }, h('div', { class: 'title' }, title, mark))), ...content);
  const field = (id, label, control, hint) =>
    h('div', { class: 'field' }, h('label', { for: id }, label), control, hint ? h('div', { class: 'hint' }, hint) : '');
  const skeleton = () => [h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' })];

  function create({ call, copyText }) {
    const state = { config: null, found: null, adding: null };
    const mineBox = h('div');
    const foundBox = h('div', {}, skeleton());
    const addBox = h('div');
    const view = h(
      'div',
      { id: 'voice-model' },
      h(
        'p',
        { class: 'muted' },
        'Whisper turns what you say into text. It runs on this computer, so your voice never leaves it. Once one is added, your AI can build dictation into your notes: ask for it from Help, Ideas to Build.',
      ),
      mineBox,
      h('h3', { class: 'sub' }, 'Found on this computer'),
      foundBox,
      h('h3', { class: 'sub' }, 'Add another'),
      addBox,
    );

    /** Try a model on a second of silence, then save it if that worked. */
    async function tryAndUse(spec, status, button) {
      button.disabled = true;
      setStatus(status, 'busy', 'Trying it on a second of silence. The first try takes a few seconds while the model loads…');
      try {
        const verdict = await call('voice_test', spec);
        if (!verdict.ok) return setStatus(status, 'bad', verdict.message);
        state.config = await call('voice_save', spec);
        state.adding = null;
        toast('Voice model saved');
        drawMine();
        drawFound();
        drawAdd();
      } catch (e) {
        setStatus(status, 'bad', String(e));
      } finally {
        button.disabled = false;
      }
    }

    // ---- the model in use

    function drawMine() {
      const c = state.config;
      if (!c?.kind) return mineBox.replaceChildren();
      const status = h('div');
      const what =
        c.kind === 'faster-whisper'
          ? 'Runs on this computer with the faster-whisper package.'
          : c.kind === 'server'
            ? `Asks the Whisper server at ${c.base_url}.`
            : `Runs ${c.command} for each recording.`;
      const again = btn('Test again', () => tryAndUse(c, status, again), 'small');
      const remove = twiceBtn('Remove', 'Click again to remove', async () => {
        try {
          state.config = await call('voice_remove');
          toast('Voice model removed');
          drawMine();
          drawFound();
        } catch (e) {
          setStatus(status, 'bad', String(e));
        }
      });
      mineBox.replaceChildren(
        panel(
          `In use: ${c.label}${c.model && c.kind !== 'command' ? ` · ${c.model}` : ''}`,
          badge('ok', 'saved'),
          h('div', { class: 'extra row' }, h('div', { class: 'grow muted small' }, what), again, remove),
          status,
        ),
      );
    }

    // ---- faster-whisper, if this computer has it

    function drawFound() {
      const f = state.found;
      if (!f) return foundBox.replaceChildren(...skeleton());
      if (!f.python) {
        const install = f.python_found ? 'python -m pip install faster-whisper' : 'pip install faster-whisper';
        return foundBox.replaceChildren(
          panel(
            'faster-whisper',
            badge('warn', 'not found'),
            h(
              'div',
              { class: 'extra muted' },
              f.python_found
                ? 'Python is here, but it doesn’t have the faster-whisper package. Run this in a terminal, then Check again.'
                : 'It is a Python package, and Python wasn’t found. Install Python, then run this in a terminal and Check again.',
            ),
            h('div', { class: 'extra row' }, h('div', { class: 'grow' }, h('code', {}, install)), btn('Copy', () => copyText(install), 'small')),
          ),
        );
      }
      const mine = state.config?.kind === 'faster-whisper' ? state.config : null;
      const select = h(
        'select',
        { id: 'fw-model', onchange: () => hint() },
        MODELS.map(([name]) => h('option', { value: name }, f.cached.includes(name) ? `${name} (downloaded)` : name)),
      );
      select.value = MODELS.some(([name]) => name === mine?.model) ? mine.model : DEFAULT_MODEL;
      const language = h('input', { type: 'text', id: 'fw-language', maxlength: '3', placeholder: 'Work it out', autocomplete: 'off', spellcheck: 'false', value: mine?.language || '' });
      const hintBox = h('div', { class: 'extra' });
      const status = h('div');
      const use = btn(mine ? 'Use these settings' : 'Use faster-whisper', () => tryAndUse({ kind: 'faster-whisper', command: f.python, model: select.value, language: language.value.trim() }, status, use), 'small primary');
      use.id = 'fw-use';
      function hint() {
        const [, suits, size] = MODELS.find(([name]) => name === select.value);
        if (f.cached.includes(select.value)) return hintBox.replaceChildren(h('div', { class: 'muted small' }, `${suits}. It is downloaded.`));
        const command = downloadCommand(f.python, select.value);
        hintBox.replaceChildren(
          h('div', { class: 'muted small' }, `${suits}. Not downloaded yet: ${size}. Run this once in a terminal. It shows nothing while it works, which can take several minutes for a big model, and it prints a folder when it is done. Then Check again.`),
          h('div', { class: 'row', style: 'margin-top:8px' }, h('div', { class: 'grow' }, h('code', {}, command)), btn('Copy', () => copyText(command), 'small')),
        );
      }
      hint();
      foundBox.replaceChildren(
        panel(
          'faster-whisper',
          [badge('ok', f.version ? `installed ${f.version}` : 'installed'), mine ? badge('ok', 'in use') : null],
          h('div', { class: 'extra' }, field('fw-model', 'Model', select), hintBox),
          h('div', { class: 'extra' }, field('fw-language', 'Language (optional)', language, 'A short code such as en. Leave it empty and Whisper works the language out.')),
          h('div', { class: 'extra row' }, h('div', { class: 'grow' }), use),
          status,
        ),
      );
    }

    // ---- a server or a program

    function drawAdd() {
      const tile = (kind, name, sub) =>
        h(
          'button',
          { class: 'tile', type: 'button', 'aria-expanded': String(state.adding === kind), onclick: () => ((state.adding = state.adding === kind ? null : kind), drawAdd()) },
          h('span', { class: 'name' }, name, h('span', { class: 'badge local' }, 'private')),
          h('span', { class: 'sub' }, sub),
        );
      addBox.replaceChildren(
        h(
          'div',
          { class: 'grid add-grid' },
          tile('server', 'Whisper server', 'A server on this computer that takes recordings at /v1/audio/transcriptions: speaches, faster-whisper-server, LocalAI…'),
          tile('command', 'A program', 'Any program that is given a recording and prints the text, such as whisper.cpp’s whisper-cli.'),
        ),
        state.adding === 'server' ? serverForm() : state.adding === 'command' ? commandForm() : '',
      );
    }

    function serverForm() {
      const status = h('div');
      const address = h('input', { type: 'text', id: 'voice-server-address', value: SERVER_ADDRESS, autocomplete: 'off', spellcheck: 'false' });
      const model = h('input', { type: 'text', id: 'voice-server-model', placeholder: 'for example Systran/faster-whisper-small', autocomplete: 'off', spellcheck: 'false' });
      const language = h('input', { type: 'text', id: 'voice-server-language', maxlength: '3', placeholder: 'Work it out', autocomplete: 'off', spellcheck: 'false' });
      const use = btn('Test and use', () => {
        if (!model.value.trim()) return setStatus(status, 'bad', 'Enter the model name the server knows.');
        tryAndUse({ kind: 'server', base_url: address.value, model: model.value, language: language.value.trim() }, status, use);
      }, 'small primary');
      return h(
        'div',
        { class: 'panel found' },
        field('voice-server-address', 'Address', address, 'On this computer only: an address like http://127.0.0.1:8000. What you say is never sent anywhere else.'),
        field('voice-server-model', 'Model', model, 'The name the server uses for it.'),
        field('voice-server-language', 'Language (optional)', language, 'A short code such as en.'),
        status,
        h('div', { class: 'actions' }, linkBtn('Cancel', () => ((state.adding = null), drawAdd())), h('span', { class: 'spacer' }), use),
      );
    }

    function commandForm() {
      const status = h('div');
      const program = h('input', { type: 'text', id: 'voice-command-program', placeholder: 'for example: whisper-cli', autocomplete: 'off', spellcheck: 'false' });
      const args = h('input', { type: 'text', id: 'voice-command-args', placeholder: '-m C:\\models\\ggml-small.bin -nt -f {file}', autocomplete: 'off', spellcheck: 'false' });
      const use = btn('Test and use', () => {
        if (!program.value.trim()) return setStatus(status, 'bad', 'Enter the program to run.');
        tryAndUse({ kind: 'command', command: program.value.trim(), args: splitArgs(args.value) }, status, use);
      }, 'small primary');
      return h(
        'div',
        { class: 'panel found' },
        field('voice-command-program', 'Program', program),
        field('voice-command-args', 'Arguments', args, 'Write {file} where the recording goes (it is added at the end if you don’t). Put "quotes" around anything that contains a space. The program has to print the text.'),
        h('div', { class: 'note' }, 'The program runs with your user permissions, once for each recording, and the recording is deleted afterwards.'),
        status,
        h('div', { class: 'actions' }, linkBtn('Cancel', () => ((state.adding = null), drawAdd())), h('span', { class: 'spacer' }), use),
      );
    }

    // ---- looking

    async function load() {
      state.found = null;
      drawFound();
      try {
        state.config = await call('voice_get');
        drawMine();
        drawAdd();
        state.found = await call('voice_detect');
      } catch (e) {
        foundBox.replaceChildren(h('div', { class: 'status bad' }, `Couldn’t check for a voice model: ${e}`));
        return;
      }
      drawFound();
    }

    return { view, load };
  }

  Object.defineProperty(window, 'VoiceConnect', { value: Object.freeze({ create }), writable: false, configurable: false });
})();
