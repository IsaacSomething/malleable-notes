// The card that asks before a web link is opened in the browser, or an attached file in another
// program (see src-tauri/src/links.rs).
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

// The heading, the button and the note under it, for each kind of question.
const WORDS = {
  link: ['Open this link in your browser?', 'Open link', 'Everything in the address is sent to that site.'],
  file: ['Open this file?', 'Open file', 'It opens in the program your computer uses for this kind of file.'],
  folder: ['Show this file in its folder?', 'Show in folder', 'Files of this kind can run programs, so the app does not open them. Open it yourself only if you know what it is.'],
};

// A page can choose when this card appears, so "Open link" waits a moment: a click or a key that
// was already on its way can't land on it. Cancel has the focus, so Enter cancels.
const ARM_MS = 600;

let agreed = null;

const answer = (open) =>
  invoke('link_answer', { open }).catch((err) => {
    $('note').textContent = String(err);
    $('note').className = 'note error';
  });

$('cancel').addEventListener('click', () => answer(null));
$('open').addEventListener('click', () => agreed && answer(agreed));
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') answer(null);
});
$('cancel').focus();

invoke('link_pending').then((question) => {
  if (!question) return answer(null);
  agreed = question.answer;
  const [title, button, note] = WORDS[question.kind];
  document.title = $('title').textContent = title;
  $('open').textContent = button;
  $('address').classList.toggle('short', question.kind !== 'link');
  $('note').textContent = note;
  $('site').textContent = question.site;
  $('address').textContent = question.address;
  setTimeout(() => ($('open').disabled = false), ARM_MS);
});
