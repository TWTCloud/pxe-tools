// SPDX-License-Identifier: LGPL-3.0-only
(() => {
  const notice = document.querySelector('[data-startup-update="pending"]');
  if (!notice) return;
  const deadline = Date.now() + 30_000;
  async function poll() {
    try {
      const response = await fetch('/init/update-status', {
        cache: 'no-store', signal: AbortSignal.timeout(4000),
      });
      if (response.status === 200) {
        notice.outerHTML = await response.text();
        return;
      }
      if (response.status === 404) {
        notice.remove();
        return;
      }
    } catch {}
    if (Date.now() < deadline) setTimeout(poll, 1200);
    else notice.remove();
  }
  poll();
})();
