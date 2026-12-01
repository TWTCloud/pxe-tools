// SPDX-License-Identifier: LGPL-3.0-only

const consoleRequestHeader = 'X-PXE-Console-Request';
let returningToLogin = false;

function reconnectIfNeeded(status, loginRequired, reason) {
  if (status !== 401 || loginRequired !== '1' || returningToLogin ||
      document.documentElement.hasAttribute('data-factory-reset-in-progress')) return;
  returningToLogin = true;
  const query = new URLSearchParams({ next: location.pathname + location.search });
  if (reason === 'idle' || reason === 'expired') query.set('reason', reason);
  location.replace('/login?' + query);
}

async function consoleFetch(input, options) {
  const headers = new Headers(options?.headers);
  headers.set(consoleRequestHeader, '1');
  const response = await fetch(input, { ...options, headers });
  reconnectIfNeeded(response.status, response.headers.get('X-PXE-Login-Required'),
    response.headers.get('X-PXE-Session-Ended'));
  return response;
}

document.addEventListener('DOMContentLoaded', () => {
  const remaining = Number(document.body.dataset.sessionRemaining);
  if (!(remaining > 0)) return;
  const activityInterval = 5000;
  let deadlineTimer;
  let activityTimer;
  let lastSent = -Infinity;

  function schedule(milliseconds) {
    clearTimeout(deadlineTimer);
    deadlineTimer = setTimeout(() => refresh(false), milliseconds);
  }

  async function refresh(activity) {
    if (returningToLogin) return;
    if (!document.documentElement.hasAttribute('data-factory-reset-in-progress')) {
      try {
        const response = await consoleFetch('/admin/session', {
          method: activity ? 'POST' : 'GET', cache: 'no-store', signal: AbortSignal.timeout?.(8000),
        });
        if (returningToLogin) return;
        if (response.ok) {
          const { remaining } = await response.json();
          if (remaining > 0) {
            schedule(remaining * 1000);
            return;
          }
        }
      } catch {
        // The server still checks the deadline on every protected request.
      }
    }
    if (!activity) schedule(activityInterval);
  }

  function recordActivity(event) {
    if (!event.isTrusted || document.hidden || activityTimer !== undefined || returningToLogin) return;
    activityTimer = setTimeout(() => {
      activityTimer = undefined;
      lastSent = performance.now();
      refresh(true);
    }, Math.max(0, lastSent + activityInterval - performance.now()));
  }

  for (const type of ['pointerdown', 'keydown', 'input', 'wheel']) {
    document.addEventListener(type, recordActivity, { capture: true, passive: true });
  }
  window.addEventListener('pageshow', event => { if (event.persisted) refresh(false); });
  schedule(remaining * 1000);
}, { once: true });
