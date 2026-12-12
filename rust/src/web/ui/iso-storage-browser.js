// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const picker = document.querySelector('[data-iso-storage-chooser]');
  if (!picker) return;
  const dialog = picker.querySelector('dialog');
  if (typeof dialog.showModal !== 'function') return;
  const input = picker.querySelector('input');
  const trigger = picker.querySelector('[data-iso-storage-open]');
  const roots = dialog.querySelector('[data-iso-storage-roots]');
  const label = dialog.querySelector('[data-iso-storage-location]');
  const scope = dialog.querySelector('[data-iso-storage-scope]');
  const list = dialog.querySelector('[data-iso-storage-list]');
  const status = dialog.querySelector('[data-iso-storage-status]');
  const refresh = dialog.querySelector('[data-iso-storage-refresh]');
  const preparationLink = refresh.querySelector('[data-iso-storage-preparation]');
  const preparation = document.getElementById('iso-storage-preparation');
  const choose = dialog.querySelector('[data-iso-storage-choose]');
  let request = 0;
  let current = '';
  let lastLocation = null;
  let showPreparation = false;

  function folderRow(name, path, unavailable, note) {
    const row = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    const title = document.createElement('span');
    title.textContent = name;
    button.append(title);
    if (unavailable) {
      button.setAttribute('aria-disabled', 'true');
    } else {
      button.dataset.directoryPath = path;
    }
    const reason = unavailable || note;
    if (reason) {
      const detail = document.createElement('small');
      detail.className = 'muted';
      detail.textContent = reason;
      title.append(detail);
    }
    row.append(button);
    return row;
  }

  async function browse(path) {
    const id = ++request;
    lastLocation = path;
    current = '';
    choose.disabled = true;
    roots.hidden = !path;
    scope.hidden = !!path;
    refresh.hidden = true;
    list.replaceChildren();
    label.textContent = path ? 'Dossier courant · ' + path : 'Espaces autorisés';
    label.focus({ preventScroll: true });
    status.textContent = 'Chargement des dossiers…';
    try {
      const url = new URL('/settings/images/storage/browse', location.origin);
      if (path) url.searchParams.set('path', path);
      const response = await consoleFetch(url, { cache: 'no-store', signal: AbortSignal.timeout?.(8000) });
      if (!response.ok) throw new Error();
      const contents = await response.json();
      if (!dialog.open || id !== request) return;
      current = contents.path ?? '';
      choose.disabled = !contents.selectable;
      refresh.hidden = false;
      const rows = contents.directories.map(directory => folderRow(
        directory.name, directory.path, directory.unavailable, directory.note));
      if (contents.parent) rows.unshift(folderRow('..  Dossier parent', contents.parent));
      list.replaceChildren(...rows);
      const messages = [];
      if (contents.selection_reason) messages.push(contents.selection_reason);
      if (!contents.directories.length) {
        messages.push(current ? 'Aucun sous-dossier à afficher.' : 'Aucun espace de stockage à afficher.');
      }
      if (contents.truncated) {
        messages.push('La liste est limitée à 256 dossiers. Vous pouvez aussi saisir le chemin.');
      }
      status.textContent = messages.join(' ');
    } catch {
      if (!dialog.open || id !== request) return;
      status.textContent = 'Impossible d’ouvrir cet emplacement. Revenez aux espaces autorisés ou réessayez.';
      refresh.hidden = false;
    }
  }

  trigger.hidden = false;
  trigger.addEventListener('click', () => {
    dialog.showModal();
    browse(lastLocation ?? input.value.trim());
  });
  input.addEventListener('input', () => { lastLocation = null; });
  list.addEventListener('click', event => {
    const directory = event.target.closest('[data-directory-path]');
    if (directory) browse(directory.dataset.directoryPath);
  });
  roots.addEventListener('click', () => browse(''));
  refresh.querySelector('[data-iso-storage-reload]').addEventListener('click', () => browse(lastLocation));
  preparationLink.addEventListener('click', () => {
    showPreparation = true;
    preparation.open = true;
    dialog.close();
  });
  dialog.querySelector('[data-iso-storage-cancel]').addEventListener('click', () => dialog.close());
  choose.addEventListener('click', () => {
    input.value = current;
    dialog.close();
  });
  dialog.addEventListener('close', () => {
    if (showPreparation) {
      showPreparation = false;
      preparation.querySelector('summary').focus();
    } else {
      trigger.focus({ preventScroll: true });
    }
  });
}, { once: true });
