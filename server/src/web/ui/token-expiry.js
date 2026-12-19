// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const form = document.querySelector('[data-token-create]');
  if (!form) return;
  const duration = form.elements.namedItem('validity');
  const dateField = form.elements.namedItem('expires_at');
  const offset = form.elements.namedItem('expiry_offset');
  const help = document.getElementById('token-expiry-timezone');
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  help.textContent = zone
    ? 'Heure locale du navigateur (' + zone + '). Choisissez une date et une heure futures.'
    : 'Heure locale du navigateur. Choisissez une date et une heure futures.';

  function updateExpiry() {
    const custom = duration.value === 'custom';
    dateField.disabled = !custom;
    dateField.required = custom;
    offset.value = '';
    dateField.setCustomValidity('');
    if (!custom || !dateField.value) return;

    const date = new Date(dateField.value);
    const utcOffset = -date.getTimezoneOffset();
    const localClock = new Date(date.getTime() + utcOffset * 60_000);
    if (Number.isNaN(localClock.getTime()) || localClock.toISOString().slice(0, 16) !== dateField.value) {
      dateField.setCustomValidity('Cette heure locale est indisponible. Choisissez une autre heure.');
      return;
    }
    offset.value = String(utcOffset);
  }

  duration.addEventListener('change', updateExpiry);
  dateField.addEventListener('input', updateExpiry);
  form.addEventListener('reset', () => queueMicrotask(updateExpiry));
  updateExpiry();
}, { once: true });
