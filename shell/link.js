// The card that asks before a web link is opened in the browser (see src-tauri/src/links.rs).
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

// A page can choose when this card appears, so "Open link" waits a moment: a click or a key that
// was already on its way can't land on it. Cancel has the focus, so Enter cancels.
const ARM_MS = 600;

let address = null;

const answer = (open) =>
  invoke('link_answer', { open }).catch((err) => {
    $('note').textContent = String(err);
    $('note').className = 'note error';
  });

$('cancel').addEventListener('click', () => answer(null));
$('open').addEventListener('click', () => address && answer(address));
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') answer(null);
});
$('cancel').focus();

invoke('link_pending').then((question) => {
  if (!question) return answer(null);
  address = question.address;
  $('site').textContent = question.site;
  $('address').textContent = question.address;
  setTimeout(() => ($('open').disabled = false), ARM_MS);
});
