// SPDX-License-Identifier: LGPL-3.0-only
(() => {
  const notice = document.querySelector('[data-startup-update]');
  if (!notice) return;
  function show(state) {
    const template = document.getElementById(`startup-${state}`);
    notice.replaceChildren(template.content.cloneNode(true));
  }
  async function poll(deadline) {
    try {
      const response = await fetch('/init/update-status', {
        cache: 'no-store', signal: AbortSignal.timeout(4000),
      });
      if (response.status === 200) {
        notice.innerHTML = await response.text();
        return;
      }
      if (response.status === 404) {
        show('unavailable');
        return;
      }
    } catch {}
    if (Date.now() < deadline) setTimeout(() => poll(deadline), 1200);
    else show('unavailable');
  }

  notice.addEventListener('submit', async event => {
    const form = event.target;
    if (!form.matches('[data-startup-retry]')) return;
    event.preventDefault();
    show('pending');
    try {
      const response = await fetch(form.action, {
        method: 'POST', redirect: 'manual', signal: AbortSignal.timeout(4000),
      });
      if (response.type === 'opaqueredirect') {
        poll(Date.now() + 30_000);
        return;
      }
    } catch {}
    show('unavailable');
  });
  if (notice.querySelector('[data-startup-pending]')) poll(Date.now() + 30_000);
})();
