// SPDX-License-Identifier: LGPL-3.0-only
let setupCodeFromLink = (() => {
  window.addEventListener('hashchange', () => {
    if (new URLSearchParams(location.hash.slice(1)).has('code')) location.reload();
  });
  const fragment = new URLSearchParams(location.hash.slice(1));
  if (!fragment.has('code')) return null;
  history.replaceState(history.state, '', location.pathname + location.search);
  const [code, duplicate] = fragment.getAll('code');
  if (duplicate !== undefined || !/^(?:[0-9]{4}-[0-9]{4}|[0-9]{8}|[0-9]{4}(?:-[0-9]{4}){3}|[0-9]{16}|[a-f0-9]{4}(?:-[a-f0-9]{4}){2}|[a-f0-9]{12}|[a-f0-9]{48})$/i.test(code)) return null;

  const input = document.getElementById('setup-code');
  if (input) {
    input.value = code;
    document.getElementById('setup-code-prefilled').hidden = false;
  } else {
    document.addEventListener('click', event => {
      const next = event.target.closest('a[data-setup-next]');
      if (next && setupCodeFromLink) next.hash = `code=${encodeURIComponent(setupCodeFromLink)}`;
    });
  }
  return code;
})();

(() => {
  const command = document.getElementById('setup-command');
  const button = document.getElementById('copy-setup-command');
  const feedback = document.getElementById('setup-command-feedback');
  if (!command || !button || !feedback) return;

  let attempt = 0;
  let resetTimer;
  button.addEventListener('click', async () => {
    const currentAttempt = ++attempt;
    clearTimeout(resetTimer);
    feedback.textContent = '';
    delete feedback.dataset.error;

    try {
      await navigator.clipboard.writeText(command.textContent);
    } catch {
      if (currentAttempt !== attempt) return;
      delete button.dataset.copied;
      const selection = window.getSelection();
      if (selection) {
        const range = document.createRange();
        range.selectNodeContents(command);
        selection.removeAllRanges();
        selection.addRange(range);
      }
      feedback.dataset.error = 'true';
      feedback.textContent = 'Copie automatique indisponible. Copiez la commande manuellement.';
      return;
    }
    if (currentAttempt !== attempt) return;
    button.dataset.copied = 'true';
    feedback.textContent = 'Commande copiée.';
    resetTimer = setTimeout(() => {
      delete button.dataset.copied;
      feedback.textContent = '';
    }, 2500);
  });
  button.hidden = false;
})();
