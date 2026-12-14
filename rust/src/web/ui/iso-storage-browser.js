// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const picker = document.querySelector('[data-iso-storage-chooser]');
  if (!picker) return;
  const dialog = picker.querySelector('dialog');
  if (typeof dialog.showModal !== 'function') return;
  const input = picker.querySelector('input');
  const trigger = picker.querySelector('[data-iso-storage-open]');
  const label = dialog.querySelector('[data-iso-storage-location]');
  const scope = dialog.querySelector('[data-iso-storage-scope]');
  const list = dialog.querySelector('[data-iso-storage-list]');
  const status = dialog.querySelector('[data-iso-storage-status]');
  const refresh = dialog.querySelector('[data-iso-storage-refresh]');
  const reload = refresh.querySelector('[data-iso-storage-reload]');
  const newFolder = dialog.querySelector('[data-iso-storage-new]');
  const nameBox = dialog.querySelector('[data-iso-storage-name-box]');
  const folderName = nameBox.querySelector('input');
  const create = dialog.querySelector('[data-iso-storage-create]');
  const choose = dialog.querySelector('[data-iso-storage-choose]');
  let request = 0;
  let current = '';
  let lastLocation = null;
  let pending = null;
  let busy = false;

  function folderRow(name, path, unavailable, note, parent = false) {
    const row = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    if (parent) row.className = 'iso-browser-parent';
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

  async function browse(path, notice = '') {
    const id = ++request;
    lastLocation = path;
    current = '';
    choose.disabled = true;
    scope.hidden = !!path;
    refresh.hidden = true;
    newFolder.hidden = true;
    nameBox.hidden = true;
    const rootRow = () => folderRow('..', '', null, 'Revenir aux emplacements de stockage', true);
    list.replaceChildren(...(path ? [rootRow()] : []));
    label.textContent = path ? 'Dossier actuel · ' + path : 'Emplacements de stockage';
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
      newFolder.hidden = !contents.can_create;
      const rows = contents.directories.map(directory => folderRow(
        directory.name, directory.path, directory.unavailable, directory.note));
      if (current) {
        rows.unshift(contents.parent
          ? folderRow('..', contents.parent, null, 'Dossier parent', true)
          : rootRow());
      }
      list.replaceChildren(...rows);
      const messages = [];
      if (notice) messages.push(notice);
      if (contents.selection_reason) messages.push(contents.selection_reason);
      if (current && !contents.can_create && !contents.selection_reason) {
        messages.push('Vous pouvez choisir ce dossier. Pour créer un dossier, ouvrez un emplacement dédié au stockage.');
      }
      if (!contents.directories.length) {
        messages.push(current ? 'Aucun sous-dossier à afficher.' : 'Aucun espace de stockage à afficher.');
      }
      if (contents.truncated) {
        messages.push('La liste est limitée à 256 dossiers. Vous pouvez aussi saisir le chemin.');
      }
      status.textContent = messages.join(' ');
    } catch {
      if (!dialog.open || id !== request) return;
      status.textContent = 'Impossible d’ouvrir ce dossier. Utilisez « .. » pour revenir ou réessayez.';
      refresh.hidden = false;
    }
  }

  async function watchCreation(job, locationRequest) {
    for (let attempt = 0; attempt < 30 && dialog.open; attempt++) {
      const response = await consoleFetch('/jobs/' + job.id + '/status', {
        cache: 'no-store', signal: AbortSignal.timeout?.(8000),
      });
      if (!response.ok) break;
      const result = await response.json();
      if (result.status === 'success') {
        pending = null;
        if (dialog.open && request === locationRequest) {
          await browse(job.path, 'Dossier créé. Vous pouvez maintenant le choisir.');
        }
        return;
      }
      if (result.status === 'failed' || result.status === 'skipped') {
        pending = null;
        if (request === locationRequest) status.textContent = result.message || 'Impossible de créer le dossier.';
        return;
      }
      await new Promise(resolve => setTimeout(resolve, 1000));
    }
    if (request === locationRequest) {
      status.textContent = 'La création est en attente. Utilisez Actualiser pour suivre le résultat.';
    }
  }

  async function createFolder() {
    if (busy) return;
    const name = folderName.value.trim();
    if (!pending && (!current || !name)) {
      status.textContent = 'Saisissez le nom du dossier.';
      folderName.focus();
      return;
    }
    busy = true;
    const locationRequest = request;
    create.disabled = newFolder.disabled = reload.disabled = true;
    status.textContent = 'Création du dossier…';
    try {
      if (!pending) {
        const response = await consoleFetch('/settings/images/storage/create', {
          method: 'POST',
          body: new URLSearchParams({parent: current, name}),
          signal: AbortSignal.timeout?.(8000),
        });
        const result = await response.json();
        if (!response.ok) {
          if (request === locationRequest) status.textContent = result.error || 'Impossible de créer le dossier.';
          return;
        }
        pending = result;
      }
      await watchCreation(pending, locationRequest);
    } catch {
      if (request === locationRequest) {
        status.textContent = pending
          ? 'Le suivi est indisponible. Utilisez Actualiser pour vérifier le résultat.'
          : 'La demande n’a pas pu être confirmée. Actualisez la liste avant de réessayer.';
      }
    } finally {
      busy = false;
      create.disabled = newFolder.disabled = reload.disabled = false;
    }
  }

  trigger.hidden = false;
  trigger.addEventListener('click', () => {
    dialog.showModal();
    if (pending) createFolder();
    else browse(lastLocation ?? input.value.trim());
  });
  input.addEventListener('input', () => { lastLocation = null; });
  list.addEventListener('click', event => {
    const directory = event.target.closest('[data-directory-path]');
    if (directory) browse(directory.dataset.directoryPath);
  });
  reload.addEventListener('click', () => {
    if (pending) createFolder();
    else browse(lastLocation ?? '');
  });
  newFolder.addEventListener('click', () => {
    nameBox.hidden = false;
    folderName.value = '';
    folderName.focus();
  });
  create.addEventListener('click', createFolder);
  folderName.addEventListener('keydown', event => {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    createFolder();
  });
  dialog.querySelector('[data-iso-storage-cancel]').addEventListener('click', () => dialog.close());
  choose.addEventListener('click', () => {
    input.value = current;
    dialog.close();
  });
  dialog.addEventListener('close', () => {
    trigger.focus({ preventScroll: true });
  });
}, { once: true });
