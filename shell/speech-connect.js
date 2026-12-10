// The Read aloud part of AI, Local Models: a text-to-speech model on this computer, which the notes
// interface can use through `notesApi.speak` (see speech.rs). It looks for Kokoro, takes a speech server
// or any program as well, lets the user choose a voice and hear it, tries what is chosen and saves it only
// if that worked, the way connecting an AI does. Plain DOM code, like voice-connect.js, and whatever comes
// from outside (a message from a program, a voice name) is only ever inserted as text.
//
// `SpeechConnect.create({ call, copyText })` gives `{ view, load }`: show `view` and call `load()`
// when the screen opens and when the user asks to check again.
(() => {
  const { h, btn, linkBtn, twiceBtn, toast, setStatus } = window.AiConnect;

  const SERVER_ADDRESS = 'http://127.0.0.1:8880';
  const PREFERRED_VOICE = 'af_heart';

  // Kokoro's voices are named by language, gender and person: af_heart is a female American English voice
  // called Heart. The model's own list is what is offered; these only say how to show a name.
  const LANGUAGES = { a: 'American English', b: 'British English', e: 'Spanish', f: 'French', h: 'Hindi', i: 'Italian', p: 'Portuguese' };
  const parseVoice = (name) => {
    const m = /^([a-z])([fm])_([a-z0-9]+)$/.exec(name);
    if (!m || !LANGUAGES[m[1]]) return null;
    return { language: LANGUAGES[m[1]], gender: m[2] === 'f' ? 'female' : 'male', person: m[3][0].toUpperCase() + m[3].slice(1) };
  };
  const voiceLabel = (name) => {
    const v = parseVoice(name);
    return v ? `${v.person}, ${v.gender}` : name;
  };

  /** Split an argument string on spaces, keeping "quoted parts" together. */
  const splitArgs = (text) => [...text.matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]);

  const badge = (kind, text) => h('span', { class: `badge ${kind}` }, text);
  const panel = (title, mark, ...content) =>
    h('div', { class: 'panel found' }, h('div', { class: 'row' }, h('div', { class: 'grow' }, h('div', { class: 'title' }, title, mark))), ...content);
  const field = (id, label, control, hint) =>
    h('div', { class: 'field' }, h('label', { for: id }, label), control, hint ? h('div', { class: 'hint' }, hint) : '');
  const skeleton = () => [h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' })];

  // ---- playing what the core made (a WAV file, as Base64)

  let context = null;
  let playing = null;
  async function play(base64) {
    const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
    context = context || new AudioContext();
    await context.resume();
    const buffer = await context.decodeAudioData(bytes.buffer);
    playing?.stop();
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(context.destination);
    playing = source;
    source.start();
    return new Promise((resolve) => {
      source.onended = () => {
        if (playing === source) playing = null;
        resolve();
      };
    });
  }

  function create({ call, copyText }) {
    const state = { config: null, found: null, adding: null };
    const mineBox = h('div');
    const foundBox = h('div', {}, skeleton());
    const addBox = h('div');
    const view = h(
      'div',
      { id: 'speech-model' },
      h(
        'p',
        { class: 'muted' },
        'A voice reads your notes aloud. It runs on this computer, so what it reads never leaves it, and you choose how it sounds. Once one is added, your AI can build a Read aloud button into your notes: ask for it from Help, Ideas to Build.',
      ),
      mineBox,
      h('h3', { class: 'sub' }, 'Found on this computer'),
      foundBox,
      h('h3', { class: 'sub' }, 'Add another'),
      addBox,
    );

    /** Make the core say a short sentence in the voice that is chosen, and play it. Returns the verdict. */
    async function hear(spec, status) {
      setStatus(status, 'busy', 'Making it. The first time takes a few seconds while the model loads…');
      try {
        const verdict = await call('speech_test', spec);
        if (!verdict.ok) {
          setStatus(status, 'bad', verdict.message);
          return verdict;
        }
        setStatus(status, 'ok', verdict.message);
        if (verdict.audio) play(verdict.audio).catch((e) => setStatus(status, 'bad', `It was made, but this window couldn’t play it: ${e}`));
        return verdict;
      } catch (e) {
        setStatus(status, 'bad', String(e));
        return { ok: false };
      }
    }

    /** Hear the voice, then save it if that worked. */
    async function tryAndUse(spec, status, button) {
      button.disabled = true;
      try {
        const verdict = await hear(spec, status);
        if (!verdict.ok) return;
        state.config = await call('speech_save', spec);
        state.adding = null;
        toast('Voice saved');
        drawMine();
        drawFound();
        drawAdd();
      } catch (e) {
        setStatus(status, 'bad', String(e));
      } finally {
        button.disabled = false;
      }
    }

    // ---- the voice in use

    function drawMine() {
      const c = state.config;
      if (!c?.kind) return mineBox.replaceChildren();
      const status = h('div');
      const what =
        c.kind === 'kokoro'
          ? 'Runs on this computer with the kokoro-onnx package.'
          : c.kind === 'server'
            ? `Asks the speech server at ${c.base_url}.`
            : `Runs ${c.command} for each text. Its own settings choose the voice.`;
      const hearIt = btn('Hear it', async () => {
        hearIt.disabled = true;
        await hear(c, status);
        hearIt.disabled = false;
      }, 'small');
      hearIt.id = 'speech-hear-saved';
      const remove = twiceBtn('Remove', 'Click again to remove', async () => {
        try {
          state.config = await call('speech_remove');
          toast('Voice removed');
          drawMine();
          drawFound();
        } catch (e) {
          setStatus(status, 'bad', String(e));
        }
      });
      mineBox.replaceChildren(
        panel(
          `In use: ${c.label}${c.voice ? ` · ${voiceLabel(c.voice)}` : ''}`,
          badge('ok', 'saved'),
          h('div', { class: 'extra row' }, h('div', { class: 'grow muted small' }, what), hearIt, remove),
          status,
        ),
      );
    }

    // ---- Kokoro, if this computer has it

    function drawFound() {
      const f = state.found;
      if (!f) return foundBox.replaceChildren(...skeleton());
      if (!f.python) {
        const copyable = (command) => h('div', { class: 'extra row' }, h('div', { class: 'grow' }, h('code', {}, command)), btn('Copy', () => copyText(command), 'small'));
        return foundBox.replaceChildren(
          panel(
            'Kokoro',
            badge('warn', 'not set up'),
            h(
              'div',
              { class: 'extra muted' },
              f.install_command
                ? 'Kokoro is a small, natural-sounding voice with dozens of voices to choose from. Run this once in a terminal. It makes a private Python environment for it, installs the package (about 100 MB), and downloads the model and its voices (about 350 MB), showing its progress as it goes. Then Check again.'
                : f.python_found
                  ? 'Python is here, but it could not run the helper. Check that it works, then Check again.'
                  : 'Kokoro is a Python package, and Python wasn’t found. Install Python (3.10 to 3.13), then come back here.',
            ),
            f.install_command ? copyable(f.install_command) : null,
          ),
        );
      }
      const mine = state.config?.kind === 'kokoro' ? state.config : null;
      const modelSelect = h(
        'select',
        { id: 'kokoro-model', onchange: () => hint() },
        f.models.map((m) => h('option', { value: m.name }, m.downloaded ? `${m.name} (downloaded)` : m.name)),
      );
      modelSelect.value = f.models.some((m) => m.name === mine?.model) ? mine.model : f.models.find((m) => m.downloaded)?.name || f.models[0]?.name || '';
      const voiceSelect = h('select', { id: 'kokoro-voice' });
      const chosenVoice = mine?.voice || PREFERRED_VOICE;
      const groups = new Map();
      for (const name of f.voices) {
        const language = parseVoice(name)?.language || 'Other voices';
        if (!groups.has(language)) groups.set(language, []);
        groups.get(language).push(name);
      }
      for (const [language, names] of groups) {
        voiceSelect.append(h('optgroup', { label: language }, names.map((n) => h('option', { value: n }, voiceLabel(n)))));
      }
      if (f.voices.includes(chosenVoice)) voiceSelect.value = chosenVoice;
      const hintBox = h('div', { class: 'extra' });
      const status = h('div');
      const spec = () => ({ kind: 'kokoro', command: f.python, model: modelSelect.value, voice: voiceSelect.value });
      const hearBtn = btn('Hear this voice', async () => {
        hearBtn.disabled = true;
        await hear(spec(), status);
        hearBtn.disabled = false;
      }, 'small');
      hearBtn.id = 'kokoro-hear';
      const use = btn(mine ? 'Use these settings' : 'Use Kokoro', () => tryAndUse(spec(), status, use), 'small primary');
      use.id = 'kokoro-use';
      function hint() {
        const m = f.models.find((x) => x.name === modelSelect.value);
        const ready = !!m?.downloaded && f.voices.length > 0;
        hearBtn.disabled = use.disabled = !ready;
        if (!m) return hintBox.replaceChildren();
        if (ready) return hintBox.replaceChildren(h('div', { class: 'muted small' }, `${m.suits}. It is downloaded.`));
        hintBox.replaceChildren(
          h('div', { class: 'muted small' }, `${m.suits}. Not downloaded yet: ${m.mb} MB. Run this once in a terminal. It shows its progress. Then Check again.`),
          h('div', { class: 'row', style: 'margin-top:8px' }, h('div', { class: 'grow' }, h('code', {}, m.download_command)), btn('Copy', () => copyText(m.download_command), 'small')),
        );
      }
      hint();
      foundBox.replaceChildren(
        panel(
          'Kokoro',
          [badge('ok', f.version ? `installed ${f.version}` : 'installed'), mine ? badge('ok', 'in use') : null],
          h('div', { class: 'extra' }, field('kokoro-model', 'Model', modelSelect), hintBox),
          h('div', { class: 'extra' }, field('kokoro-voice', 'Voice', voiceSelect, 'Choose one and press Hear this voice to listen to it before you use it.')),
          h('div', { class: 'extra row' }, h('div', { class: 'grow' }), hearBtn, use),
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
          tile('server', 'Speech server', 'A server on this computer that makes speech at /v1/audio/speech: speaches, Kokoro-FastAPI, LocalAI…'),
          tile('command', 'A program', 'Any program that is given the text and makes a WAV file, such as Piper.'),
        ),
        state.adding === 'server' ? serverForm() : state.adding === 'command' ? commandForm() : '',
      );
    }

    function serverForm() {
      const status = h('div');
      const address = h('input', { type: 'text', id: 'speech-server-address', value: SERVER_ADDRESS, autocomplete: 'off', spellcheck: 'false' });
      const model = h('input', { type: 'text', id: 'speech-server-model', placeholder: 'for example kokoro', autocomplete: 'off', spellcheck: 'false' });
      const voice = h('input', { type: 'text', id: 'speech-server-voice', placeholder: 'for example af_heart', autocomplete: 'off', spellcheck: 'false' });
      const use = btn('Test and use', () => {
        if (!model.value.trim()) return setStatus(status, 'bad', 'Enter the model name the server knows.');
        if (!voice.value.trim()) return setStatus(status, 'bad', 'Enter the name of the voice the server should use.');
        tryAndUse({ kind: 'server', base_url: address.value, model: model.value, voice: voice.value }, status, use);
      }, 'small primary');
      return h(
        'div',
        { class: 'panel found' },
        field('speech-server-address', 'Address', address, 'On this computer only: an address like http://127.0.0.1:8880. What is read is never sent anywhere else.'),
        field('speech-server-model', 'Model', model, 'The name the server uses for it.'),
        field('speech-server-voice', 'Voice', voice, 'The name of a voice the server has. It is played back to you when you press the button, so you hear it before it is saved.'),
        status,
        h('div', { class: 'actions' }, linkBtn('Cancel', () => ((state.adding = null), drawAdd())), h('span', { class: 'spacer' }), use),
      );
    }

    function commandForm() {
      const status = h('div');
      const program = h('input', { type: 'text', id: 'speech-command-program', placeholder: 'for example: piper', autocomplete: 'off', spellcheck: 'false' });
      const args = h('input', { type: 'text', id: 'speech-command-args', placeholder: '-m C:\\voices\\en_US-lessac-medium.onnx -f {output}', autocomplete: 'off', spellcheck: 'false' });
      const use = btn('Test and use', () => {
        if (!program.value.trim()) return setStatus(status, 'bad', 'Enter the program to run.');
        tryAndUse({ kind: 'command', command: program.value.trim(), args: splitArgs(args.value) }, status, use);
      }, 'small primary');
      return h(
        'div',
        { class: 'panel found' },
        field('speech-command-program', 'Program', program),
        field(
          'speech-command-args',
          'Arguments',
          args,
          'The text is sent to the program as its input, and also as a file if you write {file}. Write {output} where the WAV file goes; without it the program has to print the sound. Put "quotes" around anything that contains a space. The voice is the one these arguments choose.',
        ),
        h('div', { class: 'note' }, 'The program runs with your user permissions, once for each text, and what it was given is deleted afterwards.'),
        status,
        h('div', { class: 'actions' }, linkBtn('Cancel', () => ((state.adding = null), drawAdd())), h('span', { class: 'spacer' }), use),
      );
    }

    // ---- looking

    async function load() {
      state.found = null;
      drawFound();
      try {
        state.config = await call('speech_get');
        drawMine();
        drawAdd();
        state.found = await call('speech_detect');
      } catch (e) {
        foundBox.replaceChildren(h('div', { class: 'status bad' }, `Couldn’t check for a voice: ${e}`));
        return;
      }
      drawFound();
    }

    return { view, load };
  }

  Object.defineProperty(window, 'SpeechConnect', { value: Object.freeze({ create }), writable: false, configurable: false });
})();
