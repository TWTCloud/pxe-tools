// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const progress = document.querySelector('[data-reset-progress]');
  if (!progress) return;
  const message = progress.querySelector('[data-reset-message]');
  const form = progress.closest('[data-factory-reset]');
  const submit = form?.querySelector('button[type="submit"]');
  const confirmation = form?.querySelector('[data-reset-confirmation]');
  const actions = form?.querySelector('.account-dialog-actions');
  const error = form?.querySelector('.account-dialog-error');
  const working = 'Réinitialisation en cours…';

  function setBusy(busy) {
    document.documentElement.toggleAttribute('data-factory-reset-in-progress', busy);
    submit.disabled = busy;
    confirmation.hidden = busy;
    actions.hidden = busy;
    progress.hidden = !busy;
  }

  function reject(reason) {
    setBusy(false);
    error.textContent = reason;
    error.hidden = false;
    error.focus();
  }

  async function watch(accepted) {
    let state;
    try {
      const response = await fetch('/init/reset-status', {
        cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout?.(4000),
      });
      if (response.ok) ({ state } = await response.json());
    } catch {
      // The HTTPS listener may stop and return while the worker continues.
    }

    if (state === 'ready' || state === 'failed') {
      location.replace('/init');
      return;
    }
    if (state === 'idle') {
      if (accepted) location.replace('/admin/');
      else reject('La demande de réinitialisation n’a pas pu être confirmée. Réessayez.');
      return;
    }

    const pending = state === 'pending';
    const nextMessage = pending ? working : 'Reconnexion au serveur…';
    if (message.textContent !== nextMessage) message.textContent = nextMessage;
    setTimeout(() => watch(accepted || pending), pending ? 1500 : 2500);
  }

  if (!form) {
    watch(true);
    return;
  }

  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (submit.disabled) return;
    const body = new URLSearchParams(new FormData(form));
    error.hidden = true;
    message.textContent = working;
    setBusy(true);
    form.querySelector('h2').focus({ preventScroll: true });

    let response;
    try {
      response = await consoleFetch(form.action, {
        method: 'POST', headers: { Accept: 'application/json' }, body,
        redirect: 'error', signal: AbortSignal.timeout?.(20000),
      });
    } catch {
      // If the connection dropped after the request was sent, check its state without resubmitting.
    }
    if (!response || response.status >= 500) {
      watch(false);
    } else if (response.status === 202) {
      watch(true);
    } else {
      const reason = response.status === 409
        ? (await response.text().catch(() => '')).trim()
        : '';
      reject(reason || 'Impossible de lancer la réinitialisation. Vérifiez votre accès puis réessayez.');
      reconnectIfNeeded(response.status, response.headers.get('X-PXE-Login-Required'),
        response.headers.get('X-PXE-Session-Ended'));
    }
  });
}, { once: true });
