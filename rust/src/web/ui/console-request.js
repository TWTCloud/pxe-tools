// SPDX-License-Identifier: LGPL-3.0-only

const consoleRequestHeader = 'X-PXE-Console-Request';
let returningToLogin = false;

function reconnectIfNeeded(status, loginRequired) {
  if (status !== 401 || loginRequired !== '1' || returningToLogin ||
      document.documentElement.hasAttribute('data-factory-reset-in-progress')) return;
  returningToLogin = true;
  const query = new URLSearchParams({ next: location.pathname + location.search });
  location.replace('/login?' + query);
}

async function consoleFetch(input, options) {
  const headers = new Headers(options?.headers);
  headers.set(consoleRequestHeader, '1');
  const response = await fetch(input, { ...options, headers });
  reconnectIfNeeded(response.status, response.headers.get('X-PXE-Login-Required'));
  return response;
}
