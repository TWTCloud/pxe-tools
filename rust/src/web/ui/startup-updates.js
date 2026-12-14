// SPDX-License-Identifier: LGPL-3.0-only
(() => {
  const notice = document.querySelector('[data-startup-update]');
  if (!notice) return;
  function show(state) {
    const template = document.getElementById(`startup-${state}`);
    notice.replaceChildren(template.content.cloneNode(true));
  }
  async function poll(installing) {
    let deadline = Date.now() + (installing ? 26 * 60_000 : 30_000);
    let previous;
    while (Date.now() < deadline) {
      try {
        const response = await fetch('/init/update-status', {
          cache: 'no-store', signal: AbortSignal.timeout(4000),
        });
        if (response.status === 200 || response.status === 202) {
          const html = await response.text();
          if (html !== previous) notice.innerHTML = html;
          previous = html;
          if (notice.querySelector('[data-startup-installed]')) {
            // The service issues a new setup code when it starts again.
            setupCodeFromLink = null;
          }
          if (response.status === 200) return;
          if (!installing && notice.querySelector('[data-startup-installing]')) {
            installing = true;
            deadline = Date.now() + 26 * 60_000;
          }
        } else if (response.status === 404 && !installing) {
          show('unavailable');
          return;
        } else if (installing && previous !== null) {
          show('reconnecting');
          previous = null;
        }
      } catch {
        if (installing && previous !== null) {
          show('reconnecting');
          previous = null;
        }
      }
      await new Promise(resolve => setTimeout(resolve, 1200));
    }
    show(installing ? 'install-timeout' : 'unavailable');
  }

  notice.addEventListener('submit', async event => {
    const form = event.target;
    const installing = form.matches('[data-startup-install]');
    if (!installing && !form.matches('[data-startup-retry]')) return;
    event.preventDefault();
    const action = form.action;
    const body = installing ? new URLSearchParams(new FormData(form)) : undefined;
    if (installing && setupCodeFromLink) body.set('code', setupCodeFromLink);
    show(installing ? 'installing' : 'pending');
    try {
      const response = await fetch(action, {
        method: 'POST', body, redirect: 'manual', signal: AbortSignal.timeout(4000),
      });
      if (response.type === 'opaqueredirect') {
        poll(installing);
        return;
      }
      show(installing
        ? ([403, 429].includes(response.status) ? 'authorize' : 'install-error')
        : 'unavailable');
    } catch {
      if (installing) {
        // The server might have accepted the request just before restarting.
        poll(false);
        return;
      }
      show('unavailable');
    }
  });
  if (notice.querySelector('[data-startup-installing]')) poll(true);
  else if (notice.querySelector('[data-startup-pending]')) poll(false);
})();
