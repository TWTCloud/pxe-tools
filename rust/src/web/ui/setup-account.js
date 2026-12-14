// SPDX-License-Identifier: LGPL-3.0-only
(() => {
  const password = document.getElementById('setup-password');
  const confirmation = document.getElementById('setup-confirm');
  const toggle = document.querySelector('[data-setup-password-toggle]');
  if (!password || !confirmation || !toggle) return;
  const encoder = new TextEncoder();
  function check() {
    password.setCustomValidity(encoder.encode(password.value).length > 72
      ? 'Ce mot de passe est trop long. Choisissez une phrase plus courte.' : '');
    confirmation.setCustomValidity(confirmation.value && confirmation.value !== password.value
      ? 'Les deux mots de passe doivent correspondre.' : '');
  }
  password.addEventListener('input', check);
  confirmation.addEventListener('input', check);
  toggle.hidden = false;
  toggle.addEventListener('click', () => {
    const show = password.type === 'password';
    password.type = confirmation.type = show ? 'text' : 'password';
    toggle.textContent = show ? 'Masquer le mot de passe' : 'Afficher le mot de passe';
  });
})();
