// SPDX-License-Identifier: LGPL-3.0-only

// La console est servie en HTTP sur le réseau local : hors contexte sécurisé, navigator.clipboard
// n’existe pas et la copie passe par une zone de texte temporaire.
function copyWordFallback(word, host) {
  const buffer = document.createElement('textarea');
  buffer.value = word;
  buffer.readOnly = true;
  buffer.className = 'copy-word-buffer';
  // Dans la fenêtre modale : le reste de la page est inerte et ne peut pas recevoir le focus.
  host.append(buffer);
  buffer.focus({preventScroll: true});
  buffer.select();
  let copied = false;
  try { copied = document.execCommand('copy'); } catch { /* copie refusée par le navigateur */ }
  buffer.remove();
  return copied;
}

let copyWordPress = {x: 0, y: 0};
document.addEventListener('pointerdown', event => { copyWordPress = {x: event.clientX, y: event.clientY}; }, true);

document.addEventListener('click', async event => {
  const button = event.target.closest?.('[data-copy-word]');
  if (!button) return;
  // Un glissé à la souris et un double-clic sélectionnent le mot : ne pas déplacer le focus.
  const dragged = Math.hypot(event.clientX - copyWordPress.x, event.clientY - copyWordPress.y) > 4;
  if (event.detail > 1 || (event.detail && dragged)) return;

  const word = button.dataset.copyWord;
  const status = button.parentElement.querySelector('[role="status"]');
  let copied = false;
  if (navigator.clipboard) {
    try { await navigator.clipboard.writeText(word); copied = true; } catch { /* repli ci-dessous */ }
  }
  if (!copied) copied = copyWordFallback(word, button.parentElement);

  clearTimeout(status.copyWordTimer);
  if (!copied) {
    status.textContent = '';
    button.focus({preventScroll: true});
    getSelection().selectAllChildren(button);
    return;
  }
  status.textContent = 'Copié';
  status.copyWordTimer = setTimeout(() => { status.textContent = ''; }, 2000);
  (button.closest('label')?.control ?? button).focus({preventScroll: true});
});
