// SPDX-License-Identifier: AGPL-3.0-only

(() => {
const root = document.documentElement;
const sidebarPreference = 'pxe-sidebar-compact';
const sidebarNavigation = 'pxe-sidebar-navigation';
const desktop = matchMedia('(min-width: 921px) and (hover: hover)');
// Apply the stored preference before layout, including when following a sidebar link.
try {
  root.toggleAttribute('data-sidebar-compact', localStorage.getItem(sidebarPreference) === '1');
} catch { /* Open by default. */ }
try {
  const previous = sessionStorage.getItem(sidebarNavigation);
  if (previous !== null) sessionStorage.removeItem(sidebarNavigation);
  const navigation = JSON.parse(previous);
  const age = Date.now() - navigation?.at;
  if (root.hasAttribute('data-sidebar-compact') && desktop.matches
      && navigation?.target === location.pathname + location.search && age >= 0 && age < 10_000) {
    root.setAttribute('data-sidebar-peek', '');
  }
} catch { /* Optional state. */ }

document.addEventListener('DOMContentLoaded', () => {
(() => {
  function showLocalDates() {
    const times = document.querySelectorAll('time.component-date[data-local-time]');
    if (!times.length) return;
    let formatter;
    try {
      formatter = new Intl.DateTimeFormat('fr-FR', {
        year: 'numeric',
        month: 'short',
        day: 'numeric',
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
        timeZoneName: 'shortOffset',
      });
    } catch {
      // The server-rendered UTC text is already visible.
      return;
    }
    for (const time of times) {
      const instant = new Date(time.dateTime);
      if (Number.isFinite(instant.getTime())) time.textContent = formatter.format(instant);
    }
  }
  showLocalDates();
  document.addEventListener('pxe:live-fragments', showLocalDates);
})();

if (location.hash === '#suppression-modele') {
  const deletion = document.getElementById('suppression-modele');
  if (deletion) deletion.open = true;
}
(() => {
  const dialog = document.getElementById('quick-search');
  if (typeof dialog?.showModal !== 'function') return;
  const input = dialog.querySelector('input[type="search"]');
  const entries = [...dialog.querySelectorAll('[data-search-entry]')];
  const empty = dialog.querySelector('[data-search-empty]');
  const normalize = text => text.normalize('NFD').replace(/\p{M}/gu, '').toLocaleLowerCase('fr');
  const labels = entries.map(link => normalize(`${link.dataset.searchGroup || ''} ${link.textContent}`));
  let opener;

  function filter() {
    const terms = normalize(input.value).trim().split(/\s+/);
    entries.forEach((link, index) => { link.hidden = !terms.every(term => labels[index].includes(term)); });
    empty.textContent = `Appuyez sur Entrée pour chercher « ${input.value.trim()} » dans l’inventaire.`;
    empty.hidden = entries.some(link => !link.hidden);
  }

  function open(button) {
    if (dialog.open) return;
    const drawer = document.getElementById('mobile-navigation');
    if (document.querySelector('dialog[open]:not(#mobile-navigation)')) return;
    opener = button instanceof HTMLElement ? button : null;
    if (drawer?.open) {
      opener = document.querySelector('.mobile-toggle');
      drawer.close();
    }
    input.value = '';
    filter();
    dialog.showModal();
    input.focus();
  }

  for (const button of document.querySelectorAll('[data-search-open]')) {
    button.hidden = false;
    button.addEventListener('click', () => open(button));
  }
  document.addEventListener('keydown', event => {
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') return;
    if (document.querySelector('dialog[open]:not(#mobile-navigation):not(#quick-search)')) return;
    event.preventDefault();
    if (event.repeat) return;
    if (dialog.open) dialog.close();
    else open(document.activeElement);
  });
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return;
    const rect = dialog.getBoundingClientRect();
    if (event.clientX < rect.left || event.clientX > rect.right
        || event.clientY < rect.top || event.clientY > rect.bottom) dialog.close();
  });
  dialog.addEventListener('close', () => {
    if (opener?.isConnected && opener.getClientRects().length) {
      opener.focus({preventScroll: true});
    }
  });
  input.addEventListener('input', filter);
  input.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      event.preventDefault();
      dialog.close();
      return;
    }
    const first = entries.find(link => !link.hidden);
    if (event.key === 'ArrowDown' && first) {
      event.preventDefault();
      first.focus();
    }
  });
})();

(() => {
  const form = document.querySelector('[data-media-upload]');
  if (!form) return;
  const button = form.querySelector('button[type="submit"]');
  const status = form.querySelector('[data-media-upload-status]');
  const transfer = form.querySelector('[data-media-upload-transfer]');
  const progress = form.querySelector('progress');
  const formatter = new Intl.NumberFormat('fr-FR', { maximumFractionDigits: 2 });
  const bytes = size => size >= 1024 ** 3 ? `${formatter.format(size / 1024 ** 3)} Gio`
    : size >= 1024 ** 2 ? `${formatter.format(size / 1024 ** 2)} Mio` : `${formatter.format(size)} octets`;
  button.disabled = false;
  form.addEventListener('submit', event => {
    event.preventDefault();
    if (button.disabled) return;
    const data = new FormData(form);
    const file = data.get('file');
    if (!file?.size) return;
    const url = new URL(form.getAttribute('action'), location.href);
    for (const name of ['kind', 'profile', 'sha256']) {
      if (data.get(name)) url.searchParams.set(name, data.get(name));
    }
    const finish = message => {
      status.textContent = message;
      progress.hidden = true;
      transfer.hidden = true;
      button.disabled = false;
    };
    button.disabled = true;
    progress.value = 0;
    progress.hidden = false;
    transfer.textContent = `0 octet sur ${bytes(file.size)} · 0 %`;
    transfer.hidden = false;
    status.textContent = 'Envoi du fichier…';
    const upload = new XMLHttpRequest();
    upload.open('POST', url);
    upload.setRequestHeader('Content-Type', 'application/octet-stream');
    upload.setRequestHeader('Accept', 'application/json');
    upload.setRequestHeader(consoleRequestHeader, '1');
    upload.upload.addEventListener('progress', ({lengthComputable, loaded, total}) => {
      if (lengthComputable) {
        const percent = total ? Math.floor(100 * loaded / total) : 0;
        progress.value = percent;
        transfer.textContent = `${bytes(loaded)} sur ${bytes(total)} · ${percent} %`;
      } else {
        progress.removeAttribute('value');
        transfer.textContent = `${bytes(loaded)} envoyés · total inconnu`;
      }
    });
    upload.upload.addEventListener('load', () => {
      status.textContent = 'Fichier envoyé. Enregistrement de la tâche…';
    });
    upload.addEventListener('load', () => {
      reconnectIfNeeded(upload.status, upload.getResponseHeader('X-PXE-Login-Required'),
        upload.getResponseHeader('X-PXE-Session-Ended'));
      if (upload.status === 201) {
        try {
          const {job} = JSON.parse(upload.responseText);
          if (/^\/jobs\/[1-9][0-9]*$/.test(job)) {
            const link = document.createElement('a');
            link.href = `${job}?from=images`;
            link.textContent = 'Suivre la préparation';
            finish('Fichier envoyé. La préparation est en file d’attente.');
            status.append(' ', link);
            form.reset();
            if (data.get('kind') === 'windows-iso') location.assign(link.href);
            return;
          }
        } catch { /* Report the unexpected response below. */ }
      }
      const text = (upload.getResponseHeader('Content-Type') || '').startsWith('text/plain')
        ? upload.responseText.trim().slice(0, 300) : '';
      finish(text || 'Le fichier n’a pas pu être importé. Vérifiez votre session et réessayez.');
    });
    upload.addEventListener('error', () => finish('Connexion interrompue. Réessayez l’envoi du fichier.'));
    upload.send(file);
  });
})();

(() => {
  let list = document.querySelector('[data-job-list]');
  if (!list) return;
  const url = list.dataset.jobList;

  async function refreshList() {
    try {
      if (!document.hidden && list.getClientRects().length) {
        const response = await consoleFetch(url, {cache: 'no-store', signal: AbortSignal.timeout(8000)});
        if (response.redirected || [401, 403, 404].includes(response.status)) return;
        if (response.ok) {
          const next = new DOMParser().parseFromString(await response.text(), 'text/html').querySelector('[data-job-list]');
          if (next && next.innerHTML !== list.innerHTML) {
            const focus = list.contains(document.activeElement) ? document.activeElement.getAttribute('href') : null;
            const replacement = focus && [...next.querySelectorAll('a')].find(link => link.getAttribute('href') === focus);
            if (!focus || replacement) {
              list.replaceWith(next);
              list = next;
              replacement?.focus({preventScroll: true});
            }
          }
        }
      }
    } catch { /* Keep the last available list visible during a disconnect. */ }
    setTimeout(refreshList, 5000);
  }

  setTimeout(refreshList, 3000);
})();

(() => {
  const drawer = document.getElementById('mobile-navigation');
  const trigger = document.querySelector('.mobile-toggle');
  if (typeof drawer?.showModal !== 'function' || !trigger) return;

  const compact = matchMedia('(max-width: 920px)');
  trigger.addEventListener('click', () => {
    drawer.showModal();
    trigger.setAttribute('aria-expanded', 'true');
  });
  drawer.addEventListener('close', () => {
    trigger.setAttribute('aria-expanded', 'false');
  });
  drawer.addEventListener('click', event => {
    if (event.target === drawer || event.target.closest('a')) drawer.close();
  });
  compact.addEventListener('change', () => {
    if (!compact.matches && drawer.open) drawer.close();
  });
  document.documentElement.classList.add('navigation-ready');
})();

(() => {
  const sidebar = document.querySelector('[data-sidebar]');
  const toggle = document.querySelector('[data-sidebar-toggle]');
  if (!sidebar || !toggle) return;
  const footer = sidebar.querySelector('.sidebar-footer');
  let compact = root.hasAttribute('data-sidebar-compact');
  let peek = root.hasAttribute('data-sidebar-peek');

  function apply() {
    root.toggleAttribute('data-sidebar-compact', compact);
    root.toggleAttribute('data-sidebar-peek', compact && peek);
    const text = compact ? 'Déplier le panneau' : 'Replier le panneau';
    toggle.title = text;
    toggle.setAttribute('aria-label', text);
    toggle.setAttribute('aria-expanded', String(!compact || peek));
    toggle.querySelector('span').textContent = text;
  }

  apply();
  document.documentElement.classList.add('sidebar-enabled');
  requestAnimationFrame(() => requestAnimationFrame(() => {
    document.documentElement.classList.add('sidebar-motion');
  }));
  toggle.addEventListener('click', () => {
    peek = false;
    compact = !compact;
    try { localStorage.setItem(sidebarPreference, compact ? '1' : '0'); } catch { /* Apply for this page. */ }
    apply();
  });
  const openOnHover = event => {
    if (!compact || peek || !desktop.matches || event.pointerType === 'touch'
        || footer?.contains(event.target)) return;
    peek = true;
    apply();
  };
  function closePeek() {
    if (!peek) return;
    peek = false;
    apply();
  }
  // Desktop links load a new page. Carry a pointer preview to that destination once.
  sidebar.addEventListener('click', event => {
    if (!compact || !peek || !desktop.matches || !event.detail || event.defaultPrevented
        || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = event.target.closest('a[href]');
    if (!link || link.origin !== location.origin || link.target || link.hasAttribute('download')) return;
    const target = link.pathname + link.search;
    if (target === location.pathname + location.search) return;
    try { sessionStorage.setItem(sidebarNavigation, JSON.stringify({ target, at: Date.now() })); } catch { /* Links still navigate normally. */ }
  });
  sidebar.addEventListener('pointerenter', openOnHover);
  sidebar.addEventListener('pointermove', openOnHover);
  sidebar.addEventListener('pointerleave', event => {
    if (event.pointerType === 'touch') return;
    if (event.relatedTarget) clearNavigation();
    closePeek();
  });
  sidebar.querySelector('.rail-settings-toggle')?.addEventListener('click', () => {
    if (compact && !peek && !desktop.matches) {
      peek = true;
      apply();
    }
  });
  document.addEventListener('focusout', event => {
    if (peek && !desktop.matches && sidebar.contains(event.target) && !sidebar.contains(event.relatedTarget)) {
      closePeek();
    }
  });
  const closeOutside = event => {
    if (peek && !sidebar.contains(event.target)) {
      clearNavigation();
      closePeek();
    }
  };
  function clearNavigation() {
    try { sessionStorage.removeItem(sidebarNavigation); } catch { /* Optional state. */ }
  }
  // A new document may not receive pointerleave before its first mouse movement.
  document.addEventListener('pointermove', closeOutside);
  document.addEventListener('pointerdown', closeOutside);
  window.addEventListener('blur', closePeek);
  desktop.addEventListener('change', closePeek);
  window.addEventListener('storage', event => {
    if (event.key !== sidebarPreference && event.key !== null) return;
    compact = event.newValue === '1';
    closePeek();
    apply();
  });
})();

(() => {
  const menus = document.querySelectorAll('.profile-menu, .drawer-account');
  for (const menu of menus) {
    const appearance = menu.querySelector('.profile-appearance');
    menu.addEventListener('toggle', () => { if (!menu.open) appearance.open = false; });
    menu.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || !menu.open) return;
      // Let Escape close the mobile drawer when focus is outside the profile.
      event.preventDefault();
      event.stopPropagation();
      if (appearance.open && appearance.contains(event.target)) {
        appearance.open = false;
        appearance.querySelector('summary').focus();
        return;
      }
      menu.open = false;
      menu.querySelector('summary').focus();
    });
    menu.addEventListener('focusout', event => {
      const next = event.relatedTarget;
      // A label click in the drawer may briefly focus the dialog before its radio.
      if (next && next !== menu.closest('dialog') && !menu.contains(next)) menu.open = false;
    });
  }
  document.addEventListener('pointerdown', event => {
    for (const menu of menus) {
      if (!menu.contains(event.target)) menu.open = false;
    }
  });
})();

(() => {
  for (const fields of document.querySelectorAll('[data-account-rights]')) {
    const form = fields.form;
    const admin = form.elements.namedItem('admin');
    const scopes = Array.from(fields.querySelectorAll('input[name="scope"]'));
    const initial = scopes.map(scope => admin.defaultChecked
      ? scope.hasAttribute('data-assigned') : scope.defaultChecked);
    let assigned = initial;

    function applyRole() {
      if (admin.checked && !fields.disabled) assigned = scopes.map(scope => scope.checked);
      fields.disabled = admin.checked;
      scopes.forEach((scope, index) => { scope.checked = admin.checked || assigned[index]; });
    }

    applyRole();
    admin.addEventListener('change', applyRole);
    form.addEventListener('reset', () => {
      queueMicrotask(() => {
        assigned = initial;
        fields.disabled = admin.defaultChecked;
        applyRole();
      });
    });
  }
})();

(() => {
  for (const trigger of document.querySelectorAll('[data-account-open], [data-form-open]')) {
    const dialog = document.getElementById(trigger.hash.slice(1));
    if (typeof dialog?.showModal !== 'function') continue;
    const form = dialog.querySelector('form');
    const body = dialog.querySelector('.account-dialog-body');
    const cancel = dialog.querySelector('[data-account-close], [data-form-close]');
    const submit = form.querySelector('button[type="submit"]');
    const error = form.querySelector('.account-dialog-error');

    trigger.addEventListener('click', event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      dialog.showModal();
    });
    cancel.addEventListener('click', event => {
      if (!dialog.open) return;
      event.preventDefault();
      if (!submit.disabled) dialog.close();
    });
    dialog.addEventListener('cancel', event => {
      if (submit.disabled) event.preventDefault();
    });
    dialog.addEventListener('close', () => {
      form.reset();
      if (error) error.hidden = true;
      body.scrollTop = 0;
      trigger.focus({ preventScroll: true });
    });
    if (dialog.hasAttribute('data-dialog-reopen')) {
      dialog.removeAttribute('data-dialog-reopen');
      dialog.showModal();
      error?.focus();
    }
    // Token forms return the one-time secret. Factory reset has its own lifecycle.
    if (!trigger.hasAttribute('data-account-open')) continue;
    const submitLabel = submit.textContent;
    form.addEventListener('submit', async event => {
      if (!dialog.open) return;
      event.preventDefault();
      if (submit.disabled) return;
      submit.disabled = true;
      submit.textContent = 'Enregistrement…';
      error.hidden = true;
      let message = 'Impossible d’enregistrer le compte. Réessayez.';
      try {
        const response = await consoleFetch(form.getAttribute('action'), {
          method: 'POST',
          body: new URLSearchParams(new FormData(form)),
        });
        if (response.redirected) {
          location.reload();
          return;
        }
        if (response.status === 422 || response.status === 409) {
          message = (await response.text()).trim() || message;
        } else if (response.status === 401 || response.status === 403) {
          message = 'Accès refusé. Vérifiez votre connexion et vos droits.';
        }
      } catch {
        // Keep the form open so it can be submitted again.
      }
      submit.disabled = false;
      submit.textContent = submitLabel;
      error.textContent = message;
      error.hidden = false;
      error.focus();
    });
  }
})();

(() => {
  const menu = document.querySelector('[data-notifications]');
  if (!menu) return;
  const trigger = menu.querySelector('[data-notification-bell]');
  const panel = menu.querySelector('dialog');
  const count = menu.querySelector('[data-notification-count]');
  const status = menu.querySelector('[data-notification-status]');
  const list = menu.querySelector('[data-notification-list]');
  const read = menu.querySelector('[data-notification-read]');
  const filters = menu.querySelectorAll('[data-notification-filter]');
  const markIcons = menu.querySelector('[data-notification-mark-icons]').content;
  const closeIcon = menu.querySelector('[data-toast-close-icon]').content;
  const browser = menu.querySelector('[data-notification-browser]');
  const browserState = menu.querySelector('[data-notification-browser-state]');
  const browserToggle = menu.querySelector('[data-notification-browser-toggle]');
  const announcement = document.querySelector('[data-notification-announcement]');
  const toasts = document.querySelector('[data-toast-region]');
  const key = 'pxe-notifications:' + menu.dataset.account;
  const announcedKey = 'pxe-notifications-announced:' + menu.dataset.account;
  const browserKey = 'pxe-notifications-browser:' + menu.dataset.account;
  const toastLimit = 3;
  const toastDuration = { success: 6000, info: 6000, error: 10_000 };
  const recentSeconds = 10 * 60;
  let entries = [];
  let snapshot = '';
  let loading = false;
  let expired = false;
  let error = '';
  let filter = 'all';
  let seen = loadSeen() ?? new Set();
  let canStore = true;
  let announced = null;
  let queued = [];

  function loadSeen() {
    try {
      const values = JSON.parse(localStorage.getItem(key));
      return new Set(Array.isArray(values) ? values.slice(-100) : []);
    } catch {
      return null;
    }
  }

  function utc(at) {
    return new Date(at * 1000).toISOString().slice(0, 19).replace('T', ' ') + ' UTC';
  }

  function ago(at) {
    const minutes = Math.floor(Math.max(0, Date.now() / 1000 - at) / 60);
    if (minutes < 1) return 'à l’instant';
    if (minutes < 60) return `il y a ${minutes} min`;
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return `il y a ${hours} h`;
    const days = Math.floor(hours / 24);
    return days === 1 ? 'hier' : `il y a ${days} j`;
  }

  function update() {
    const pending = entries.filter(entry => !seen.has(entry.key)).length;
    const active = document.activeElement;
    let focusWasHidden = false;
    for (const row of list.children) {
      const marked = seen.has(row.dataset.key);
      row.classList.toggle('is-unread', !marked);
      row.hidden = filter === 'unread' && marked;
      focusWasHidden ||= row.hidden && row.contains(active);
      const mark = row.querySelector('[data-notification-mark]');
      const action = marked ? 'Marquer comme non lue' : 'Marquer comme lue';
      mark.setAttribute('aria-label', action);
      mark.title = action;
      mark.children[0].toggleAttribute('hidden', marked);
      mark.children[1].toggleAttribute('hidden', !marked);
      const time = row.querySelector('time');
      if (time) time.textContent = ago(Date.parse(time.dateTime) / 1000);
    }
    for (const button of filters) {
      button.setAttribute('aria-pressed', String(button.dataset.notificationFilter === filter));
    }
    const label = pending > 1 ? `${pending} notifications non lues` : '1 notification non lue';
    const message = pending ? label : '';
    if (announcement.textContent !== message) announcement.textContent = message;
    trigger.setAttribute('aria-label', pending ? 'Notifications, ' + label : 'Notifications');
    count.textContent = pending;
    count.hidden = !pending;
    read.disabled = !pending;
    if (panel.open && (focusWasHidden || (active === read && read.disabled))) {
      menu.querySelector('[data-notification-filter][aria-pressed="true"]').focus({ preventScroll: true });
    }
    const visible = filter === 'all' ? entries.length : pending;
    let feedback = error;
    if (!feedback && !snapshot) feedback = 'Chargement des notifications…';
    if (!feedback && !visible) {
      feedback = filter === 'unread' ? 'Aucune notification non lue.' : 'Aucune notification récente.';
    }
    if (status.textContent !== feedback) status.textContent = feedback;
    status.hidden = !feedback;
  }

  function render(items) {
    const version = JSON.stringify(items);
    if (version === snapshot) {
      update();
      return;
    }
    snapshot = version;
    entries = items;
    const active = document.activeElement;
    const focused = list.contains(active) ? active.closest('li')?.dataset.key : null;
    let focusedRow;
    list.replaceChildren(...items.map(entry => {
      const row = document.createElement('li');
      row.dataset.key = entry.key;
      row.className = 'notification-row notification-row--' + entry.tone;
      const body = document.createElement('div');
      body.className = 'notification-row-content';
      const link = document.createElement('a');
      link.className = 'notification-title';
      link.href = entry.href;
      link.textContent = entry.title;
      const meta = document.createElement('p');
      meta.className = 'notification-meta';
      if (entry.detail) meta.append(entry.detail);
      if (entry.at !== null) {
        const time = document.createElement('time');
        time.dateTime = new Date(entry.at * 1000).toISOString();
        time.title = utc(entry.at);
        meta.append(entry.detail ? ' · ' : '', time);
      }
      const mark = document.createElement('button');
      mark.type = 'button';
      mark.className = 'button button--quiet notification-mark';
      mark.dataset.notificationMark = '';
      mark.append(markIcons.cloneNode(true));
      body.append(link, meta);
      row.append(body, mark);
      if (entry.key === focused) focusedRow = row;
      return row;
    }));
    update();
    if (focused && panel.open) {
      const row = focusedRow?.hidden ? null : focusedRow;
      const target = (active.matches('button') && row?.querySelector('button')) ||
        row?.querySelector('a') || menu.querySelector('[data-notification-filter][aria-pressed="true"]');
      target.focus({ preventScroll: true });
    }
  }

  function browserAlerts() {
    try {
      return typeof Notification === 'function' && Notification.permission === 'granted' &&
        localStorage.getItem(browserKey) === '1';
    } catch {
      return false;
    }
  }

  function renderBrowser() {
    if (typeof Notification !== 'function' || !isSecureContext) return;
    const enabled = browserAlerts();
    const denied = Notification.permission === 'denied';
    browser.hidden = false;
    browserState.textContent = denied ? 'bloquées dans les réglages du site.'
      : enabled ? 'activées quand l’onglet est en arrière-plan.'
        : 'être alerté quand l’onglet est en arrière-plan.';
    browserToggle.hidden = denied;
    browserToggle.textContent = enabled ? 'Désactiver' : 'Activer';
  }

  function alertBrowser(entry) {
    if (!document.hidden || !browserAlerts()) return;
    try {
      const alert = new Notification(entry.title, {
        body: entry.detail, tag: entry.key, icon: '/console-assets/mark.svg',
      });
      alert.addEventListener('click', () => {
        window.focus();
        location.assign(entry.href);
      });
    } catch {
      // Android browsers only allow notifications from a service worker.
    }
  }

  function toast({ title, detail, href, tone }) {
    const node = document.createElement('div');
    node.className = 'toast toast--' + tone;
    const body = document.createElement('div');
    body.className = 'toast-body';
    const heading = document.createElement(href ? 'a' : 'strong');
    heading.className = 'toast-title';
    heading.textContent = title;
    if (href) heading.href = href;
    body.append(heading);
    if (detail) {
      const text = document.createElement('p');
      text.textContent = detail;
      body.append(text);
    }
    const close = document.createElement('button');
    close.type = 'button';
    close.className = 'button button--quiet';
    close.setAttribute('aria-label', 'Fermer ce message');
    close.append(closeIcon.cloneNode(true));
    const timer = document.createElement('span');
    timer.className = 'toast-timer';
    let remaining = toastDuration[tone] ?? toastDuration.info;
    timer.style.animationDuration = remaining + 'ms';
    node.append(body, close, timer);
    let started = performance.now();
    let handle = setTimeout(dismiss, remaining);
    let paused = false;
    let hovered = false;
    function dismiss() {
      clearTimeout(handle);
      node.remove();
    }
    function pause() {
      if (paused) return;
      paused = true;
      clearTimeout(handle);
      remaining -= performance.now() - started;
    }
    function resume() {
      if (!paused || hovered || node.contains(document.activeElement)) return;
      paused = false;
      started = performance.now();
      handle = setTimeout(dismiss, Math.max(remaining, 1500));
    }
    node.addEventListener('pointerenter', () => {
      hovered = true;
      pause();
    });
    node.addEventListener('pointerleave', () => {
      hovered = false;
      resume();
    });
    node.addEventListener('focusin', pause);
    node.addEventListener('focusout', event => { if (!node.contains(event.relatedTarget)) resume(); });
    node.addEventListener('keydown', event => { if (event.key === 'Escape') dismiss(); });
    close.addEventListener('click', dismiss);
    toasts.prepend(node);
    while (toasts.children.length > toastLimit) toasts.lastElementChild.remove();
  }

  function showQueued() {
    const fresh = queued;
    queued = [];
    if (fresh.length > toastLimit) {
      const failures = fresh.filter(entry => entry.tone === 'error').length;
      toast({
        title: `${fresh.length} nouvelles notifications`,
        detail: failures ? `Dont ${failures} en échec.` : 'Le détail est dans le menu Notifications.',
        href: null,
        tone: failures ? 'error' : 'info',
      });
      return;
    }
    for (const entry of fresh.reverse()) toast(entry);
  }

  // Each event is announced once per account and browser, even across pages and
  // tabs; the first visit only records what already exists.
  function announce(items) {
    let known = announced;
    try {
      const stored = JSON.parse(localStorage.getItem(announcedKey));
      if (Array.isArray(stored)) known = new Set(stored);
    } catch { /* Keep this page's memory. */ }
    const now = Date.now() / 1000;
    const fresh = known
      ? items.filter(entry => !known.has(entry.key) && (entry.at === null || now - entry.at < recentSeconds))
      : [];
    announced = new Set([...(known ?? []), ...items.map(entry => entry.key)].slice(-200));
    try { localStorage.setItem(announcedKey, JSON.stringify([...announced])); } catch { /* Memory only. */ }
    for (const entry of fresh) alertBrowser(entry);
    if (panel.open || !fresh.length) return;
    queued.push(...fresh);
    if (!document.hidden) showQueued();
  }

  async function refresh() {
    if (loading || expired || (document.hidden && !browserAlerts())) return;
    loading = true;
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 8000);
    try {
      const response = await consoleFetch(menu.dataset.notifications, {
        headers: { Accept: 'application/json' }, cache: 'no-store', signal: controller.signal,
      });
      expired = response.redirected || [401, 403].includes(response.status);
      if (!response.ok || expired) throw new Error();
      error = '';
      const items = await response.json();
      render(items);
      announce(items);
    } catch {
      error = expired ? 'Reconnectez-vous pour recevoir les notifications.' : 'Notifications indisponibles. Un nouvel essai aura lieu automatiquement.';
      if (expired) render([]);
      else update();
    } finally {
      clearTimeout(timeout);
      loading = false;
    }
  }

  function setRead(keys, marked) {
    if (canStore) seen = loadSeen() ?? seen;
    for (const key of keys) {
      seen.delete(key);
      if (marked) seen.add(key);
    }
    seen = new Set([...seen].slice(-100));
    if (canStore) {
      try { localStorage.setItem(key, JSON.stringify([...seen])); } catch { canStore = false; }
    }
    update();
  }

  function closePanel(returnFocus) {
    if (!panel.open) return;
    panel.close();
    trigger.setAttribute('aria-expanded', 'false');
    if (returnFocus) trigger.focus({ preventScroll: true });
  }

  for (const button of filters) {
    button.addEventListener('click', () => {
      filter = button.dataset.notificationFilter;
      update();
    });
  }
  read.addEventListener('click', () => setRead(entries.map(entry => entry.key), true));
  list.addEventListener('click', event => {
    const row = event.target.closest('[data-notification-mark]')?.closest('li');
    if (row) setRead([row.dataset.key], row.classList.contains('is-unread'));
  });
  browserToggle.addEventListener('click', async () => {
    if (browserAlerts()) {
      try { localStorage.removeItem(browserKey); } catch { /* Nothing stored. */ }
    } else if (await Notification.requestPermission() === 'granted') {
      try { localStorage.setItem(browserKey, '1'); } catch { /* Not kept on this browser. */ }
    }
    renderBrowser();
  });
  window.addEventListener('storage', event => {
    if (event.key === browserKey || event.key === null) renderBrowser();
    if (canStore && (event.key === key || event.key === null)) {
      seen = loadSeen() ?? seen;
      update();
    }
  });
  renderBrowser();
  if (typeof panel.show !== 'function') return;
  trigger.disabled = false;
  trigger.addEventListener('click', () => {
    if (panel.open) {
      closePanel(false);
      return;
    }
    panel.show();
    trigger.setAttribute('aria-expanded', 'true');
    menu.querySelector('[data-notification-filter][aria-pressed="true"]').focus({ preventScroll: true });
    refresh();
  });
  menu.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || !panel.open) return;
    event.preventDefault();
    closePanel(true);
  });
  menu.addEventListener('focusout', event => {
    if (event.relatedTarget && !menu.contains(event.relatedTarget)) closePanel(false);
  });
  document.addEventListener('pointerdown', event => {
    if (!menu.contains(event.target)) closePanel(false);
  });
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && queued.length) showQueued();
    refresh();
  });
  setInterval(refresh, 15_000);
  refresh();

  if (menu.hasAttribute('data-check-updates') && !document.querySelector('[data-update-phase]')) {
    const checkUpdates = () => {
      if (expired || document.hidden) return;
      consoleFetch('/settings/updates', {
        method: 'POST', headers: { Accept: 'application/json' },
        body: new URLSearchParams({ action: 'auto' }), cache: 'no-store',
        signal: AbortSignal.timeout(8000),
      }).catch(() => {});
    };
    checkUpdates();
    setInterval(checkUpdates, 15 * 60_000);
  }
})();

(() => {
  const panel = document.querySelector('[data-update-phase]');
  if (!panel) return;
  const pending = phase => ['queued', 'checking', 'install_queued', 'installing', 'reboot_queued', 'rebooting'].includes(phase);
  const route = '/settings/updates';
  const authenticationLost = response => response.redirected || [401, 403].includes(response.status);

  async function request(body) {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 8000);
    try {
      const response = await consoleFetch(body ? route : route + '/status', {
        headers: { Accept: 'application/json' },
        cache: 'no-store',
        signal: controller.signal,
        ...(body && { method: 'POST', body }),
      });
      const hasStatus = !authenticationLost(response) && (response.ok || response.status === 409);
      const update = hasStatus ? await response.json() : null;
      return { response, update };
    } finally {
      clearTimeout(timeout);
    }
  }

  const check = panel.querySelector('[data-update-action="check"]');
  const install = panel.querySelector('[data-update-action="install"]');
  const reboot = panel.querySelector('[data-update-action="reboot"]');
  const restart = panel.querySelector('[data-update-restart]');
  const checkButton = check.querySelector('button');
  const installButton = install.querySelector('button');
  const activity = panel.querySelector('[data-update-activity]');
  const progress = panel.querySelector('[data-update-progress]');
  const percent = panel.querySelector('[data-update-percent]');
  const message = panel.querySelector('[data-update-message]');
  const notes = panel.querySelectorAll('[data-update-notes]');
  const review = panel.querySelector('#update-review');
  const reviewOpen = panel.querySelector('[data-update-review-open]');
  const reviewTitle = review.querySelector('h2');
  const reviewInstalled = review.querySelector('[data-update-review-installed]');
  const reviewCandidate = review.querySelector('[data-update-review-candidate]');
  const preferences = panel.querySelectorAll('[data-update-preferences]');
  const channel = panel.querySelector('[data-update-channel]');
  const reviewList = panel.querySelector('[data-update-review-list]');
  const systemName = panel.querySelector('[data-update-system-name]');
  const systemRelease = panel.querySelector('[data-update-system-release]');
  const debianVersion = panel.querySelector('[data-update-debian-version]');
  const systemStatus = panel.querySelector('[data-update-system-status]');
  const systemDetails = panel.querySelector('[data-update-system-details]');
  const systemPackages = panel.querySelector('[data-update-system-packages]');
  const diagnostic = panel.querySelector('[data-update-diagnostic]');
  const blockers = panel.querySelector('[data-update-blockers]');
  const blockersList = panel.querySelector('[data-update-blockers-list]');
  const blockersEmpty = panel.querySelector('[data-update-blockers-empty]');
  const packages = panel.querySelectorAll('[data-update-package]');
  let phase = panel.dataset.updatePhase;
  let deadline = 0;
  let tracking = false;
  let operation;
  let unconfirmed = false;
  let reviewRequested = false;

  function announce(text) {
    if (message.textContent !== text) message.textContent = text;
  }

  function setTracking(active) {
    tracking = active;
    activity.hidden = !active;
    if (!active) renderProgress(null);
    checkButton.setAttribute('aria-disabled', String(active));
    installButton.setAttribute('aria-disabled', String(active || pending(phase)));
    reviewOpen.setAttribute('aria-disabled', String(active || pending(phase)));
    reboot.querySelector('button').disabled = active;
    for (const control of channel.querySelectorAll('select, button')) {
      control.disabled = active || pending(phase);
    }
    checkButton.disabled = installButton.disabled = false;
  }

  function renderProgress(value) {
    if (value == null) progress.removeAttribute('value');
    else progress.value = value;
    percent.textContent = value == null ? '' : value + ' %';
  }

  function openRequestedReview() {
    if (!reviewRequested || tracking || pending(phase)) return;
    reviewRequested = false;
    if (!reviewOpen.hidden) review.showModal();
  }

  function renderPackages(update) {
    for (const row of packages) {
      const name = row.dataset.updatePackage;
      const installed = update.installed[name];
      const candidate = update.candidates[name];
      row.querySelector('[data-update-installed]').textContent = installed ?? (name === 'pxe-tools' ? 'À vérifier' : '—');
      row.querySelector('[data-update-candidate]').textContent = candidate ?? '—';
      const hidden = name !== 'pxe-tools' && !update.install_module && !installed && !candidate;
      if (hidden && row.contains(document.activeElement)) checkButton.focus({ preventScroll: true });
      row.hidden = hidden;
    }
    for (const link of notes) link.href = update.release_notes;
  }

  function textElement(tag, text) {
    const element = document.createElement(tag);
    element.textContent = text;
    return element;
  }

  function renderSystem(system) {
    systemName.textContent = system?.name ?? '';
    const release = system?.debian_available;
    systemRelease.hidden = !release;
    debianVersion.textContent = release ? 'Debian ' + release + ' est disponible' : '';
    const rows = system?.packages;
    const count = rows?.length ?? 0;
    systemStatus.textContent = rows == null
      ? (system?.name ? 'Impossible de lire les mises à jour système dans les index APT locaux.'
        : 'Vérifiez les mises à jour pour consulter les paquets du serveur.')
      : count === 0 ? 'Aucune mise à jour système dans les index APT locaux.'
        : count === 1 ? '1 paquet système peut être mis à jour.' : count + ' paquets système peuvent être mis à jour.';
    systemDetails.hidden = count === 0;
    if (!count) systemDetails.open = false;
    systemPackages.replaceChildren(...(rows ?? []).map(packageInfo => {
      const line = document.createElement('tr');
      const name = textElement('th', packageInfo.name);
      name.scope = 'row';
      line.append(name, textElement('td', packageInfo.installed), textElement('td', packageInfo.candidate));
      return line;
    }));
  }

  function renderResult(update) {
    install.elements.plan.value = update.plan;
    channel.elements.channel.value = update.channel;
    reviewOpen.hidden = install.hidden = !update.available;
    if (!update.available && (review.contains(document.activeElement) || document.activeElement === reviewOpen)) {
      if (review.open) review.close();
      checkButton.focus({ preventScroll: true });
    }
    const changes = Array.from(packages).filter(row => update.available && update.candidates[row.dataset.updatePackage]);
    const primary = changes[0]?.dataset.updatePackage ?? 'pxe-tools';
    const isModule = primary === 'pxe-tools-ansible';
    reviewTitle.textContent = isModule ? 'Mise à jour du module Ansible' : 'Mise à jour de TWT Deploy';
    reviewInstalled.textContent = update.installed[primary] ?? '—';
    reviewCandidate.textContent = update.candidates[primary] ?? '—';
    reviewList.hidden = changes.length < 2;
    reviewList.replaceChildren(...changes.slice(1).map(row => {
      const name = row.dataset.updatePackage;
      const item = document.createElement('div');
      item.append(textElement('dt', row.querySelector('dt span').textContent));
      for (const [label, version] of [['Installée', update.installed[name] ?? '—'], ['Disponible', update.candidates[name]]]) {
        const slot = document.createElement('dd');
        slot.append(textElement('span', label), textElement('strong', version));
        item.append(slot);
      }
      return item;
    }));
    renderSystem(update.system);
    if (!update.reboot_required) {
      if (restart.contains(document.activeElement)) checkButton.focus({ preventScroll: true });
      restart.querySelector('details').open = false;
    }
    restart.hidden = !update.reboot_required;
    diagnostic.hidden = !['failed', 'reboot_failed'].includes(update.phase);
    const entries = update.blockers ?? [];
    blockersList.replaceChildren(...entries.map(entry => {
      const item = document.createElement('li');
      const link = document.createElement('a');
      link.href = entry.href;
      link.textContent = entry.title;
      item.append(link);
      if (entry.detail) {
        const detail = document.createElement('span');
        detail.textContent = entry.detail;
        item.append(detail);
      }
      return item;
    }));
    blockersEmpty.hidden = entries.length > 0;
    blockersList.hidden = entries.length === 0;
    blockers.hidden = !['busy', 'reboot_busy'].includes(update.phase);
  }

  async function poll(body) {
    try {
      const { response, update } = await request(body);
      if (authenticationLost(response)) {
        setTracking(false);
        announce('Rechargez la page pour vous reconnecter.');
        return;
      }
      if (update) {
        const requestUnconfirmed = unconfirmed && !body && update.phase === phase;
        phase = panel.dataset.updatePhase = update.phase;
        unconfirmed = false;
        renderPackages(update);
        if (!pending(phase)) {
          setTracking(false);
          renderResult(update);
          if (response.status === 409) announce(operation === 'reboot'
            ? 'Le redémarrage du serveur est indisponible.'
            : 'La version proposée a changé. Vérifiez-la avant de l’installer.');
          else if (requestUnconfirmed) announce('La demande a échoué. Réessayez.');
          else announce(update.message);
          openRequestedReview();
          return;
        }
        if (['install_queued', 'installing'].includes(phase)) operation = 'install';
        if (['reboot_queued', 'rebooting'].includes(phase)) {
          operation = 'reboot';
          if (restart.contains(document.activeElement)) checkButton.focus({ preventScroll: true });
          restart.hidden = true;
          restart.querySelector('details').open = false;
        }
        renderProgress(update.progress);
        announce(update.message);
      } else if (body) {
        unconfirmed = true;
      }
    } catch {
      if (body) unconfirmed = true;
      if (operation === 'reboot') announce('Redémarrage demandé. Reconnexion à la console…');
      if (operation === 'install') announce('Reconnexion à la console…');
    }
    if (Date.now() < deadline) {
      setTimeout(poll, 3000);
    } else {
      setTracking(false);
      announce('La console ne répond pas. Vérifiez les mises à jour pour reprendre le suivi.');
    }
  }

  function follow(form) {
    const body = form && !pending(phase) ? new URLSearchParams(new FormData(form)) : undefined;
    operation = body?.get('action')
      ?? (['install_queued', 'installing'].includes(phase) ? 'install'
        : ['reboot_queued', 'rebooting'].includes(phase) ? 'reboot' : 'check');
    unconfirmed = false;
    deadline = Date.now() + (operation === 'reboot' ? 3 : 26) * 60_000;
    setTracking(true);
    if (body) {
      blockers.hidden = true;
      renderProgress(null);
      announce({
        install: 'Préparation de l’installation…',
        reboot: 'Demande de redémarrage en cours…',
        check: 'Recherche des mises à jour…',
      }[operation]);
    }
    poll(body);
  }

  let savingPreference = false;
  for (const form of preferences) {
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (savingPreference) return;
      const button = form.querySelector('button');
      const feedback = form.querySelector('p');
      feedback.textContent = '';
      savingPreference = true;
      button.setAttribute('aria-busy', 'true');
      try {
        const { response, update } = await request(new URLSearchParams({ action: button.value }));
        if (!response.ok || typeof update?.automatic !== 'boolean') {
          throw new Error('Preference not saved');
        }
        for (const preference of preferences) {
          const control = preference.querySelector('button');
          control.setAttribute('aria-checked', String(update.automatic));
          control.value = update.automatic ? 'auto-disable' : 'auto-enable';
          preference.querySelector('p').textContent = '';
        }
      } catch {
        feedback.textContent = 'Impossible d’enregistrer la préférence. Réessayez.';
      } finally {
        savingPreference = false;
        button.removeAttribute('aria-busy');
      }
    });
  }

  if (typeof review.showModal === 'function') {
    const target = new URL(location.href);
    if (target.searchParams.get('review') === '1' || target.hash === '#update-review') {
      target.searchParams.delete('review');
      if (target.hash === '#update-review') target.hash = '';
      history.replaceState(history.state, '', target.pathname + target.search + target.hash);
      reviewRequested = true;
      openRequestedReview();
    }
    reviewOpen.setAttribute('aria-haspopup', 'dialog');
    reviewOpen.addEventListener('click', event => {
      event.preventDefault();
      if (!tracking && !pending(phase)) review.showModal();
    });
    for (const close of review.querySelectorAll('[data-update-review-close]')) {
      close.addEventListener('click', event => {
        event.preventDefault();
        review.close();
      });
    }
    review.addEventListener('close', () => {
      (reviewOpen.hidden || tracking ? checkButton : reviewOpen).focus({ preventScroll: true });
    });
  }
  for (const form of [check, install, reboot]) {
    form.addEventListener('submit', event => {
      event.preventDefault();
      if (tracking || (form !== check && pending(phase))) return;
      if (form === install && review.open) review.close();
      if (form === install && location.hash === '#update-review') {
        history.replaceState(history.state, '', location.pathname + location.search);
      }
      follow(form);
    });
  }
  if (pending(phase)) follow();
})();

(() => {
  if (!document.querySelector('[data-image-progress]')) return;

  document.addEventListener('click', event => {
    const link = event.target.closest('[data-image-delete-open], [data-image-delete-close]');
    if (!link || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;

    if (link.hasAttribute('data-image-delete-open')) {
      const dialog = document.getElementById(link.hash.slice(1));
      if (typeof dialog?.showModal !== 'function') return;
      event.preventDefault();
      link.focus({ preventScroll: true });
      dialog.showModal();
    } else {
      const dialog = link.closest('dialog[open]');
      if (!dialog) return;
      event.preventDefault();
      dialog.close();
    }
  });
})();

(() => {
  let section = document.querySelector('[data-image-progress]');
  const active = '[data-state="pending"], [data-state="preparing"], [data-state="downloading"], [data-state="stalled"], [data-state="deleting"]';
  const needsRefresh = () => section?.hasAttribute('data-active-transfers') || section?.querySelector(active);
  if (!needsRefresh()) return;

  const url = new URL('/api/images-status', location.origin);
  url.search = location.search;

  async function poll() {
    try {
      const response = await consoleFetch(url, { cache: 'no-store' });
      if (response.redirected || [401, 403, 404].includes(response.status)) return;
      if (response.ok) {
        const next = new DOMParser().parseFromString(await response.text(), 'text/html')
          .querySelector('[data-image-progress]');
        if (!next) return;
        const rows = [...next.querySelectorAll('[data-image-id]')];
        const existing = [...section.querySelectorAll('[data-image-id]')];
        const layout = rows => rows.map(row => `${row.dataset.imageGroup}:${row.dataset.imageId}`).join();
        if (layout(rows) !== layout(existing)) {
          if (section.contains(document.activeElement) || section.querySelector('dialog[open],.image-row-options[open]')) {
            setTimeout(poll, 2500);
            return;
          }
          section.replaceWith(next);
          section = next;
        } else {
          section.toggleAttribute('data-active-transfers', next.hasAttribute('data-active-transfers'));
          const count = section.querySelector('[data-image-transfer-count]');
          const nextCount = next.querySelector('[data-image-transfer-count]');
          count.textContent = nextCount.textContent;
          count.hidden = nextCount.hidden;
          for (const [index, row] of rows.entries()) {
            const current = existing[index];
            const stateChanged = current.dataset.state !== row.dataset.state;
            if (stateChanged && current.querySelector('[data-image-actions]')?.contains(document.activeElement)) {
              setTimeout(poll, 2500);
              return;
            }
            current.dataset.state = row.dataset.state;
            for (const part of ['[data-download-status]', '[data-image-details]', '[data-image-actions]']) {
              const source = row.querySelector(part);
              const target = current.querySelector(part);
              if (source && target && (part !== '[data-image-actions]' || stateChanged) &&
                  source.innerHTML !== target.innerHTML) {
                target.replaceChildren(...source.childNodes);
              }
            }
          }
        }
        if (!needsRefresh()) return;
      }
    } catch {
      // Keep the last known progress visible during a temporary outage.
    }
    setTimeout(poll, 2500);
  }

  setTimeout(poll, 1000);
})();

document.addEventListener('keydown', event => {
  const menu = event.target.closest('.image-row-options[open]');
  if (event.key === 'Escape' && menu && !document.querySelector('dialog[open]')) {
    menu.open = false;
    menu.querySelector('summary').focus();
  }
});

document.addEventListener('click', event => {
  for (const menu of document.querySelectorAll('.image-row-options[open]')) {
    if (!menu.contains(event.target) && !document.querySelector('dialog[open]')) menu.open = false;
  }
});

(() => {
  const catalog = document.getElementById('catalogue');
  const active = '[data-catalog-state="pending"], [data-catalog-state="downloading"], [data-catalog-state="preparing"], [data-catalog-state="deleting"]';
  if (!catalog?.querySelector(active)) return;

  async function poll() {
    try {
      const response = await consoleFetch('/settings/images/add', {
        cache: 'no-store', signal: AbortSignal.timeout(8000),
      });
      if (response.redirected || [401, 403, 404].includes(response.status)) return;
      if (response.ok) {
        const page = new DOMParser().parseFromString(await response.text(), 'text/html');
        if (!page.querySelector('#catalogue')) return;
        const updates = new Map([...page.querySelectorAll('[data-catalog-entry]')]
          .map(cell => [cell.dataset.catalogEntry, cell]));
        let changed = false;
        for (const cell of catalog.querySelectorAll(active)) {
          const next = updates.get(cell.dataset.catalogEntry);
          if (!next) {
            cell.dataset.catalogState = 'unavailable';
            cell.textContent = 'Non proposée';
            changed = true;
          } else if (next.dataset.catalogState !== cell.dataset.catalogState) {
            cell.replaceWith(next);
            changed = true;
          }
        }
        if (changed) catalog.dispatchEvent(new Event('change'));
        if (!catalog.querySelector(active)) return;
      }
    } catch {
      // The visible status remains available while the request is retried.
    }
    setTimeout(poll, 2500);
  }

  setTimeout(poll, 1000);
})();

(() => {
  const rail = document.querySelector('[data-catalog-tabs]');
  if (!rail) return;
  const list = rail.querySelector('[role="tablist"]');
  const tabs = [...list.querySelectorAll('[role="tab"]')];
  const panels = tabs.map(tab => document.getElementById(tab.getAttribute('aria-controls')));
  const previous = rail.querySelector('[data-tab-scroll="-1"]');
  const next = rail.querySelector('[data-tab-scroll="1"]');
  if (!tabs.length || panels.some(panel => !panel)) return;
  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

  function activate(index, reveal = false) {
    tabs.forEach((tab, position) => {
      const selected = position === index;
      tab.setAttribute('aria-selected', String(selected));
      tab.tabIndex = selected ? 0 : -1;
      panels[position].hidden = !selected;
    });
    if (reveal) revealTab(tabs[index]);
  }

  function updateArrows() {
    const canScrollBack = !previous.hidden && list.scrollLeft > 1;
    const canScrollForward = !next.hidden && list.scrollLeft + list.clientWidth < list.scrollWidth - 1;
    previous.setAttribute('aria-disabled', String(!canScrollBack));
    next.setAttribute('aria-disabled', String(!canScrollForward));
    previous.tabIndex = canScrollBack ? 0 : -1;
    next.tabIndex = canScrollForward ? 0 : -1;
    rail.toggleAttribute('data-overflow-start', canScrollBack);
    rail.toggleAttribute('data-overflow-end', canScrollForward);
  }

  function updateLayout() {
    const focused = document.activeElement;
    // Measure the tabs without the gutters, which exist only while the list overflows.
    const width = tabs.at(-1).getBoundingClientRect().right - tabs[0].getBoundingClientRect().left;
    const scrollable = width > list.clientWidth + 1;
    rail.toggleAttribute('data-scrollable', scrollable);
    previous.hidden = next.hidden = !scrollable;
    updateArrows();
    const selected = list.querySelector('[aria-selected="true"]');
    if (!scrollable && (focused === previous || focused === next)) selected.focus({ preventScroll: true });
    revealTab(selected);
  }

  function tabViewport() {
    const bounds = list.getBoundingClientRect();
    const edge = parseFloat(getComputedStyle(list).scrollPaddingInlineStart) || 0;
    return {
      left: bounds.left + (previous.hidden ? 0 : edge),
      right: bounds.right - (next.hidden ? 0 : edge),
    };
  }

  function revealTab(tab, behavior = 'auto') {
    const viewport = tabViewport();
    const bounds = tab.getBoundingClientRect();
    if (bounds.left < viewport.left - 1) {
      list.scrollBy({ left: bounds.left - viewport.left, behavior });
    } else if (bounds.right > viewport.right + 1) {
      list.scrollBy({ left: bounds.right - viewport.right, behavior });
    }
  }

  tabs.forEach((tab, index) => {
    const panel = panels[index];
    panel.setAttribute('role', 'tabpanel');
    panel.setAttribute('aria-labelledby', tab.id);
    panel.tabIndex = 0;
    tab.addEventListener('click', () => activate(index, true));
  });
  list.addEventListener('keydown', event => {
    const index = tabs.indexOf(event.target);
    if (index < 0) return;
    let target;
    switch (event.key) {
      case 'ArrowLeft': target = (index + tabs.length - 1) % tabs.length; break;
      case 'ArrowRight': target = (index + 1) % tabs.length; break;
      case 'Home': target = 0; break;
      case 'End': target = tabs.length - 1; break;
      default: return;
    }
    event.preventDefault();
    activate(target, true);
    tabs[target].focus({ preventScroll: true });
  });
  list.addEventListener('focusin', event => {
    if (tabs.includes(event.target)) revealTab(event.target);
  });
  for (const arrow of [previous, next]) {
    arrow.addEventListener('click', () => {
      if (arrow.getAttribute('aria-disabled') === 'true') return;
      const viewport = tabViewport();
      const target = arrow === next
        ? tabs.find(tab => tab.getBoundingClientRect().right > viewport.right + 1)
        : tabs.findLast(tab => tab.getBoundingClientRect().left < viewport.left - 1);
      if (target) revealTab(target, reducedMotion.matches ? 'auto' : 'smooth');
    });
  }
  list.addEventListener('scroll', updateArrows, { passive: true });
  const linked = panels.findIndex(panel => '#' + panel.id === location.hash);
  activate(Math.max(0, linked));
  rail.hidden = false;
  const observer = new ResizeObserver(updateLayout);
  observer.observe(rail);
  tabs.forEach(tab => observer.observe(tab));
  updateLayout();
})();

(() => {
  const form = document.querySelector('[data-catalog-selection]');
  if (!form) return;
  const submit = form.querySelector('button[type="submit"]');
  function update() {
    const selection = [...form.elements].filter(input => input.name === 'image' && input.checked);
    const count = selection.length;
    submit.disabled = count === 0;
    submit.textContent = count ? `Télécharger la sélection (${count})` : 'Télécharger la sélection';
  }
  form.closest('#catalogue').addEventListener('change', update);
  window.addEventListener('pageshow', update);
  update();
})();

(() => {
  const catalog = document.getElementById('catalogue');
  const status = catalog?.querySelector('[data-catalog-refresh]');
  if (!status) return;
  const form = catalog.querySelector('[data-catalog-refresh-form]');
  const button = form?.querySelector('button');
  const label = status.querySelector('[data-catalog-refresh-label]');
  const meter = status.querySelector('[data-catalog-refresh-progress]');
  const progress = meter.querySelector('progress');
  const percent = meter.querySelector('.update-percent');
  const pending = state => state === 'pending' || state === 'running';
  let tracking = false;
  let failures = 0;

  function setTracking(active) {
    tracking = active;
    if (button) button.setAttribute('aria-disabled', String(active));
  }

  function render(state, message, value = null) {
    status.dataset.catalogRefresh = state;
    if (label.textContent !== message) label.textContent = message;
    meter.hidden = state !== 'running';
    if (value === null) progress.removeAttribute('value');
    else if (progress.getAttribute('value') !== value) progress.setAttribute('value', value);
    percent.textContent = value === null ? '' : value + ' %';
  }

  async function updateVersions() {
    const response = await consoleFetch('/settings/images/add', { cache: 'no-store', signal: AbortSignal.timeout(8000) });
    if (!response.ok || response.redirected) return false;
    const page = new DOMParser().parseFromString(await response.text(), 'text/html');
    const image = 'input[name="image"]';
    const selection = new Set([...catalog.querySelectorAll(`${image}:checked`)]
      .map(input => input.getAttribute('aria-label')));
    const focused = catalog.contains(document.activeElement) && document.activeElement.matches(image)
      ? document.activeElement.getAttribute('aria-label') : null;
    const tables = page.querySelectorAll('[data-catalog-versions]');
    if (!tables.length) return false;
    for (const table of tables) {
      const current = catalog.querySelector(`[data-catalog-versions="${table.dataset.catalogVersions}"]`);
      if (!current) return false;
      for (const group of [...current.tBodies]) group.remove();
      current.append(...table.tBodies);
      for (const input of current.querySelectorAll(image)) {
        const label = input.getAttribute('aria-label');
        input.checked = selection.has(label);
        if (label === focused) input.focus({ preventScroll: true });
      }
    }
    const source = catalog.querySelector('[data-catalog-source-status]');
    const nextSource = page.querySelector('[data-catalog-source-status]');
    if (source && nextSource && source.textContent !== nextSource.textContent) {
      source.textContent = nextSource.textContent;
    }
    catalog.dispatchEvent(new Event('change'));
    return true;
  }

  async function poll() {
    try {
      const response = await consoleFetch('/settings/images/refresh-button', {
        cache: 'no-store', signal: AbortSignal.timeout(8000),
      });
      if (response.redirected || [401, 403].includes(response.status)) {
        setTracking(false);
        render('failed', 'Reconnectez-vous pour actualiser.');
        return;
      }
      if (!response.ok) throw new Error();
      const next = new DOMParser().parseFromString(await response.text(), 'text/html')
        .querySelector('[data-catalog-refresh]');
      const message = next?.querySelector('[data-catalog-refresh-label]')?.textContent;
      if (!message) throw new Error();
      const state = next.dataset.catalogRefresh;
      if (state === 'success' && !(await updateVersions())) throw new Error();
      render(state, message, next.querySelector('progress').getAttribute('value'));
      failures = 0;
      if (!pending(state)) {
        setTracking(false);
        return;
      }
    } catch {
      if (++failures >= 3) {
        setTracking(false);
        render('failed', 'Suivi indisponible. Réessayez.');
        return;
      }
    }
    setTimeout(poll, 2000);
  }

  form?.addEventListener('submit', async event => {
    event.preventDefault();
    if (tracking) return;
    failures = 0;
    setTracking(true);
    render('requesting', 'Actualisation demandée…');
    try {
      const response = await consoleFetch(form.action, {
        method: 'POST', body: new URLSearchParams(new FormData(form)),
        redirect: 'manual', signal: AbortSignal.timeout(8000),
      });
      // The regular form redirects to the catalogue. Follow the job instead.
      if (!response.ok && response.type !== 'opaqueredirect') throw new Error();
    } catch {
      setTracking(false);
      render('failed', 'Demande non confirmée. Réessayez.');
      return;
    }
    poll();
  });
  if (pending(status.dataset.catalogRefresh)) {
    setTracking(true);
    setTimeout(poll, 1000);
  }
})();

(() => {
  let list = document.getElementById('activity-list');
  const freshness = document.querySelector('[data-activity-refresh]');
  if (!list || !freshness) return;

  const url = new URL('/activity/list', location.origin);
  url.search = location.search;

  async function refresh() {
    try {
      if (!document.hidden && !list.contains(document.activeElement)) {
        url.searchParams.set('sig', list.dataset.sig);
        const response = await consoleFetch(url, { cache: 'no-store' });
        if (response.redirected || [401, 403, 404].includes(response.status)) return;
        if (response.status === 200) {
          const next = new DOMParser().parseFromString(await response.text(), 'text/html')
            .getElementById('activity-list');
          if (next && !list.contains(document.activeElement)) {
            list.replaceWith(next);
            list = next;
          }
        }
        if (response.ok) {
          const utc = new Date().toISOString().slice(11, 19);
          freshness.textContent = `Dernière actualisation à ${utc} UTC`;
        }
      }
    } catch {
      // Leave the latest results visible and try again.
    }
    setTimeout(refresh, 5000);
  }

  setTimeout(refresh, 5000);
})();

(() => {
  const panel = document.querySelector('[data-network-job]');
  if (!panel || !['pending', 'running'].includes(panel.dataset.networkState)) return;
  const reconnect = panel.querySelector('[data-network-reconnect]');
  const progress = panel.querySelector('[data-network-progress]');
  const phases = new Map([...panel.querySelectorAll('[data-network-phase]')]
    .map(element => [element.dataset.networkPhase, element]));

  async function refresh() {
    try {
      if (!document.hidden) {
        const response = await consoleFetch(panel.dataset.networkJob, {
          cache: 'no-store', headers: { Accept: 'application/json' }, signal: AbortSignal.timeout(6000),
        });
        if (!response.ok || response.redirected) throw new Error();
        const { status } = await response.json();
        const phase = phases.has(status) ? status : 'failed';
        if (phase !== panel.dataset.networkState) {
          phases.get(panel.dataset.networkState).hidden = true;
          phases.get(phase).hidden = false;
          panel.dataset.networkState = phase;
        }
        reconnect.hidden = true;
        if (!['pending', 'running'].includes(phase)) {
          progress.hidden = true;
          return;
        }
      }
    } catch {
      reconnect.hidden = false;
    }
    setTimeout(refresh, 2500);
  }

  refresh();
})();

(() => {
  function initialize() {
    const journal = document.querySelector('[data-job-journal]');
    const tools = journal?.querySelector('[data-journal-tools]');
    if (!tools || journal.hasAttribute('data-journal-ready')) return;
    journal.setAttribute('data-journal-ready', '');
    const sizes = [80, 90, 100, 115, 130, 150];
    const key = 'pxe-journal-text-size';
    const buttons = [...tools.querySelectorAll('[data-journal-step]')];
    const output = tools.querySelector('[data-journal-size]');
    let index = 2;
    try {
      const saved = sizes.indexOf(Number(localStorage.getItem(key)));
      if (saved >= 0) index = saved;
    } catch { /* Keep the default in this tab. */ }

    function render() {
      journal.dataset.journalZoom = String(sizes[index]);
      output.value = sizes[index] + ' %';
      buttons[0].disabled = index === 0;
      buttons[1].disabled = index === sizes.length - 1;
    }

    for (const button of buttons) {
      button.addEventListener('click', () => {
        index += Number(button.dataset.journalStep);
        render();
        if (button.disabled) buttons.find(control => !control.disabled).focus();
        try { localStorage.setItem(key, String(sizes[index])); } catch { /* Optional preference. */ }
      });
    }
    render();
    tools.hidden = false;
  }
  initialize();
  document.addEventListener('pxe:live-fragments', initialize);
})();

(() => {
  const selectedJob = document.querySelector('.job-item[aria-current="true"]');
  if (selectedJob) document.addEventListener('pxe:live-fragments', () => {
    const badge = document.querySelector('.job-detail-pane .job-detail-heading .status-badge');
    if (badge) selectedJob.querySelector('.status-badge')?.replaceWith(badge.cloneNode(true));
  });

  let panels = [...document.querySelectorAll('[data-live-fragment]')];
  if (!panels.length) return;
  const url = panels[0].dataset.liveFragment;
  panels = panels.filter(panel => panel.dataset.liveFragment === url);
  const task = /^\/jobs\/[1-9][0-9]*\/poll$/.test(url);
  let lastResponse = '';
  let countdown;

  function tick() {
    const clock = panels[0].querySelector('[data-power-until]');
    if (!clock) return;
    const seconds = Math.max(0, Number(clock.dataset.powerUntil) - Math.floor(Date.now() / 1000));
    clock.textContent = `${Math.floor(seconds / 60)} min ${String(seconds % 60).padStart(2, '0')} s`;
  }

  function reading(panel, ignoreSummary = false) {
    const selection = document.getSelection();
    const focused = document.activeElement;
    return (panel.contains(focused) && !(ignoreSummary && focused.matches('summary')))
      || (selection && !selection.isCollapsed && panel.contains(selection.anchorNode));
  }

  function updateJournal(panel, next) {
    const currentDetails = panel.querySelector('[data-job-journal]');
    const nextDetails = next.querySelector('[data-job-journal]');
    const oldLog = currentDetails.querySelector('[data-live-log]');
    const position = oldLog?.scrollTop;
    const tail = oldLog && oldLog.scrollHeight - oldLog.clientHeight - position < 12;
    const children = [...nextDetails.children].slice(1);
    for (const part of [...currentDetails.children].slice(1)) part.remove();
    currentDetails.append(...children);
    currentDetails.removeAttribute('data-journal-ready');
    const log = currentDetails.querySelector('[data-live-log]');
    if (log && oldLog) log.scrollTop = tail ? log.scrollHeight : position;
    panel.toggleAttribute('data-live-terminal', next.hasAttribute('data-live-terminal'));
  }

  function updateSelection(form) {
    if (!form) return;
    const options = [...form.querySelectorAll('input[name="machine_ids[]"]')];
    const count = options.filter(input => input.checked).length;
    const all = form.querySelector('[data-fleet-all]');
    all.closest('label').hidden = false;
    all.checked = !!options.length && count === options.length;
    all.indeterminate = count > 0 && count < options.length;
    form.querySelector('[data-fleet-count]').textContent = count ? `${count} sélectionné${count > 1 ? 's' : ''}` : '';
    for (const button of form.querySelectorAll('button[formaction]')) button.disabled = count === 0;
  }

  for (const part of panels) updateSelection(part.querySelector('[data-fleet-selection]'));
  document.addEventListener('change', event => {
    const form = event.target.closest('[data-fleet-selection]');
    if (!form) return;
    if (event.target.matches('[data-fleet-all]')) {
      for (const input of form.querySelectorAll('input[name="machine_ids[]"]')) input.checked = event.target.checked;
    }
    updateSelection(form);
  });

  async function refresh() {
    try {
      if (!document.hidden && (task || !panels.some(panel => reading(panel)))) {
        const response = await consoleFetch(url, { cache: 'no-store', signal: AbortSignal.timeout(8000) });
        if (response.redirected || [401, 403, 404].includes(response.status)) {
          clearInterval(countdown);
          return;
        }
        if (response.ok) {
          const html = await response.text();
          if (html !== lastResponse && (task || !panels.some(panel => reading(panel)))) {
            const nextPanels = [...new DOMParser().parseFromString(html, 'text/html').querySelectorAll('[data-live-fragment]')];
            let deferred = false;
            panels = panels.map(panel => {
              const next = nextPanels.find(candidate => candidate.dataset.liveFragment === url
                && candidate.dataset.livePart === panel.dataset.livePart);
              if (!next) return panel;
              if (task) {
                const journal = panel.dataset.livePart === 'journal';
                if (reading(panel, journal)) {
                  deferred = true;
                  return panel;
                }
                if (journal) {
                  updateJournal(panel, next);
                  return panel;
                }
              }
              const expanded = Array.from(panel.querySelectorAll('details'), item => item.open);
              next.querySelectorAll('details').forEach((item, index) => { item.open = !!expanded[index]; });
              const selected = new Set([...panel.querySelectorAll('input[name="machine_ids[]"]:checked')].map(input => input.value));
              const nextSelection = next.querySelector('[data-fleet-selection]');
              if (nextSelection) {
                for (const input of nextSelection.querySelectorAll('input[name="machine_ids[]"]')) input.checked = selected.has(input.value);
                updateSelection(nextSelection);
              }
              const previousLog = panel.querySelector('[data-live-log]');
              const nextLog = next.querySelector('[data-live-log]');
              const previousTop = previousLog?.scrollTop;
              const tail = previousLog && previousLog.scrollHeight - previousLog.clientHeight - previousTop < 12;
              const previousLeft = panel.querySelector('.component-table')?.scrollLeft;
              panel.replaceWith(next);
              if (previousLog && nextLog) nextLog.scrollTop = tail ? nextLog.scrollHeight : previousTop;
              const table = next.querySelector('.component-table');
              if (table && previousLeft) table.scrollLeft = previousLeft;
              return next;
            });
            if (!deferred) lastResponse = html;
            document.dispatchEvent(new Event('pxe:live-fragments'));
            tick();
            if (panels.every(panel => panel.hasAttribute('data-live-terminal'))) return;
          }
        }
      }
    } catch {
      // A brief disconnect leaves the latest observation visible.
    }
    setTimeout(refresh, 5000);
  }

  if (url.endsWith('/suivi')) {
    tick();
    countdown = setInterval(tick, 1000);
  }
  if (panels.some(panel => !panel.hasAttribute('data-live-terminal'))) setTimeout(refresh, 5000);
})();

(() => {
  const mode = document.querySelector('[data-acme-mode]');
  const privateFields = document.querySelector('[data-acme-private]');
  if (!mode || !privateFields) return;

  function syncMode() {
    const active = mode.value === 'private';
    for (const field of privateFields.querySelectorAll('input, textarea')) field.disabled = !active;
  }
  mode.addEventListener('change', () => {
    syncMode();
    privateFields.open = mode.value === 'private';
  });
  syncMode();
})();
for (const preset of document.querySelectorAll('[data-deploy-preset]')) {
  const manual = preset.form.querySelector('[data-deploy-manual]');
  const rootPassword = preset.form.querySelector('[data-root-password]');
  const rootMode = preset.form.querySelector('[name="root_login_mode"]');
  const imageSelect = preset.form.querySelector('[data-deploy-image]');
  const notice = preset.form.querySelector('[data-deploy-media-notice]');
  const message = notice.querySelector('[data-deploy-media-message]');
  const recovery = notice.querySelector('[data-deploy-media-link]');
  const choice = notice.querySelector('[data-deploy-replace]');
  const replace = choice.querySelector('input');
  const catalog = recovery.getAttribute('href');
  const catalogPage = catalog.split('#')[0];
  const images = [...imageSelect.options].filter(option => option.value);
  const update = () => {
    const model = preset.selectedOptions[0];
    const hasModel = !!model?.value;
    if (manual) manual.hidden = manual.disabled = hasModel;
    for (const recipe of preset.form.querySelectorAll('[data-recipe]')) {
      recipe.hidden = recipe.disabled = recipe.dataset.recipe !== preset.value;
    }
    // The choice made for this installation wins over the model.
    const root = rootMode?.value ? rootMode.value === 'enabled' : model?.dataset.root === 'yes';
    if (rootPassword) rootPassword.hidden = rootPassword.disabled = !root;
    const sameSystem = image => !hasModel || image.dataset.system === model.dataset.system;
    const compatible = image => sameSystem(image) &&
      (!hasModel || ((!model.dataset.version || image.dataset.version === model.dataset.version) &&
        (!model.dataset.series || image.dataset.series === model.dataset.series)));
    const missing = !images.some(compatible);
    const canReplace = missing && hasModel && images.some(sameSystem);
    notice.hidden = !missing;
    choice.hidden = replace.disabled = !canReplace;
    if (!canReplace) replace.checked = false;
    if (missing) {
      const pin = hasModel && (model.dataset.version || model.dataset.series);
      message.textContent = hasModel
        ? (pin ? `L’image ${pin} du modèle est indisponible pour cette cible.` : 'Aucune image du modèle n’est prête pour cette cible.')
        : 'Aucune image n’est prête pour cette cible.';
      const system = hasModel && model.dataset.system;
      recovery.href = system
        ? `${catalogPage}#catalog-panel-${system === 'rhel' ? 'rhel9' : system}`
        : catalog;
    }
    for (const image of images) {
      const allowed = compatible(image) || (canReplace && replace.checked && sameSystem(image));
      image.disabled = image.hidden = !allowed;
      if (image.selected && !allowed) imageSelect.value = '';
    }
  };
  // A model may propose a hostname. It fills the field until the administrator types one.
  const hostname = preset.form.querySelector('[name="hostname"]');
  const initialName = hostname?.value;
  const proposed = () => preset.selectedOptions[0]?.dataset.hostname;
  // A redisplayed form, with its model already chosen, may carry a typed name.
  // The saved configuration proposes no name: a model picked afterwards still may.
  let typed = !!preset.value && !preset.selectedOptions[0].hasAttribute('data-saved') && initialName !== proposed();
  hostname?.addEventListener('input', () => { typed = true; });
  preset.addEventListener('change', () => {
    if (hostname && !typed) hostname.value = proposed() ?? initialName;
    replace.checked = false;
    update();
  });
  replace.addEventListener('change', update);
  rootMode?.addEventListener('change', update);
  update();
}

for (const disk of document.querySelectorAll('[data-erase-disk]')) {
  const target = disk.form.querySelector('[data-erase-target]');
  const consent = disk.form.querySelector('[name="confirm"]');
  const unnamed = target.textContent;
  const update = () => {
    target.textContent = disk.value ? `de ${disk.selectedOptions[0].textContent}` : unnamed;
  };
  disk.addEventListener('change', () => {
    consent.checked = false;
    update();
  });
  update();
}

for (const preset of document.querySelectorAll('[data-winpe-preset]')) {
  const disk = preset.form.querySelector('[data-winpe-disk]');
  const setup = preset.form.querySelector('[data-winpe-setup]');
  const account = preset.form.querySelector('[data-winpe-account]');
  const serverAccount = preset.form.querySelector('[data-winpe-server-account]');
  const update = () => {
    const option = preset.selectedOptions[0];
    const stock = option?.hasAttribute('data-winpe-stock') === true;
    const server = option?.hasAttribute('data-winpe-server') === true;
    const automatic = stock && setup.querySelector('[value="unattended"]').checked;
    disk.hidden = !stock;
    disk.disabled = !stock;
    setup.hidden = !stock;
    setup.disabled = !stock;
    for (const input of disk.elements ?? disk.querySelectorAll('select, input')) input.required = stock;
    // Both sets share field names: only the enabled one is submitted.
    for (const [fields, active] of [[account, automatic && !server], [serverAccount, automatic && server]]) {
      fields.hidden = !active;
      fields.disabled = !active;
      for (const input of fields.querySelectorAll('input, select')) input.required = active && input.name !== 'product_key';
      if (!active) fields.querySelector('[name="password"]').value = '';
    }
  };
  preset.addEventListener('change', update);
  setup.addEventListener('change', event => {
    if (event.target.name === 'setup_mode') update();
  });
  update();
}

}, { once: true });
})();
