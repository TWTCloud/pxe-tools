// SPDX-License-Identifier: LGPL-3.0-only
(() => {
  const password = document.getElementById('setup-password');
  const confirmation = document.getElementById('setup-confirm');
  if (!password || !confirmation) return;
  const encoder = new TextEncoder();
  function check() {
    password.setCustomValidity(encoder.encode(password.value).length > 72
      ? 'Ce mot de passe est trop long. Choisissez une phrase plus courte.' : '');
    confirmation.setCustomValidity(confirmation.value && confirmation.value !== password.value
      ? 'Les deux mots de passe doivent correspondre.' : '');
  }
  password.addEventListener('input', check);
  confirmation.addEventListener('input', check);
  for (const toggle of document.querySelectorAll('[data-setup-password-toggle]')) {
    const field = document.getElementById(toggle.getAttribute('aria-controls'));
    const eye = toggle.querySelector('[data-password-show]');
    const eyeOff = toggle.querySelector('[data-password-hide]');
    toggle.hidden = false;
    toggle.addEventListener('click', () => {
      const show = field.type === 'password';
      field.type = show ? 'text' : 'password';
      toggle.setAttribute('aria-label', show ? toggle.dataset.hide : toggle.dataset.show);
      eye.hidden = show;
      eyeOff.hidden = !show;
    });
  }
})();
