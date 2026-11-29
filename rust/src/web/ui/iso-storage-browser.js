// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const picker = document.querySelector('[data-iso-storage-chooser]');
  if (!picker) return;
  const dialog = picker.querySelector('dialog');
  if (typeof dialog.showModal !== 'function') return;
  const input = picker.querySelector('input');
  const trigger = picker.querySelector('[data-iso-storage-open]');
  const up = dialog.querySelector('[data-iso-storage-up]');
  const label = dialog.querySelector('[data-iso-storage-location]');
  const list = dialog.querySelector('[data-iso-storage-list]');
  const status = dialog.querySelector('[data-iso-storage-status]');
  const choose = dialog.querySelector('[data-iso-storage-choose]');
  let request = 0;
  let current = '';
  let parent = '';

  async function browse(path) {
    const id = ++request;
    current = '';
    parent = '';
    choose.disabled = true;
    up.disabled = !path;
    list.replaceChildren();
    label.textContent = path || 'Emplacements du serveur';
    label.focus({ preventScroll: true });
    status.textContent = 'Chargement des dossiers…';
    try {
      const url = new URL('/settings/images/storage/browse', location.origin);
      if (path) url.searchParams.set('path', path);
      const response = await consoleFetch(url, { cache: 'no-store', signal: AbortSignal.timeout(8000) });
      if (!response.ok) throw new Error();
      const contents = await response.json();
      if (!dialog.open || id !== request) return;
      current = contents.path ?? '';
      parent = contents.parent ?? '';
      up.disabled = !current;
      choose.disabled = !contents.selectable;
      list.replaceChildren(...contents.directories.map(directory => {
        const row = document.createElement('li');
        const button = document.createElement('button');
        button.type = 'button';
        button.dataset.directoryPath = directory.path;
        button.textContent = directory.name;
        row.append(button);
        return row;
      }));
      const messages = [];
      if (!contents.directories.length) {
        messages.push(current ? 'Aucun sous-dossier accessible.' : 'Aucun emplacement disponible.');
      }
      if (current && !contents.selectable) {
        messages.push('Ce dossier doit être préparé pour le stockage des ISO.');
      }
      if (contents.truncated) {
        messages.push('La liste est limitée à 256 dossiers. Vous pouvez aussi saisir le chemin.');
      }
      status.textContent = messages.join(' ');
    } catch {
      if (!dialog.open || id !== request) return;
      status.textContent = 'Impossible d’ouvrir cet emplacement. Revenez à la liste ou fermez et réessayez.';
    }
  }

  trigger.hidden = false;
  trigger.addEventListener('click', () => {
    dialog.showModal();
    browse(input.value.trim());
  });
  list.addEventListener('click', event => {
    const directory = event.target.closest('[data-directory-path]');
    if (directory) browse(directory.dataset.directoryPath);
  });
  up.addEventListener('click', () => browse(parent));
  dialog.querySelector('[data-iso-storage-cancel]').addEventListener('click', () => dialog.close());
  choose.addEventListener('click', () => {
    input.value = current;
    dialog.close();
  });
  dialog.addEventListener('close', () => trigger.focus({ preventScroll: true }));
}, { once: true });
