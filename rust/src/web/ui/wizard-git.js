// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const form = document.querySelector('[data-wizard-git]');
  if (!form) return;
  const { git, repo_url: repository, repo_branch: branch, git_probe: probe, git_lookup: verify } = form.elements;
  const status = form.querySelector('#wizard-git-status');
  const next = form.querySelector('[data-wizard-next]');
  const placeholder = branch.firstElementChild.cloneNode(true);
  const initialMessage = 'Vérifiez le dépôt pour afficher ses branches.';
  let remembered = branch.dataset.previous;
  let active;

  function validRepository(value) {
    if (value.length > 1024 || /[\s?#]/.test(value) || !value.endsWith('.git')) return false;
    if (/^git@[A-Za-z0-9._-]+:.+\.git$/.test(value)) return true;
    try {
      const { protocol, hostname, username, password, pathname } = new URL(value);
      return hostname && pathname.length > 5 && !password &&
        ((protocol === 'https:' && !username) || (protocol === 'ssh:' && (!username || username === 'git')));
    } catch { return false; }
  }

  function controls() {
    verify.disabled = !git.checked || !validRepository(repository.value.trim()) || Boolean(active);
    next.disabled = git.checked && (branch.disabled || !branch.value);
  }

  function clearChoices(message) {
    branch.replaceChildren(placeholder.cloneNode(true));
    branch.disabled = true;
    probe.value = '';
    status.textContent = message;
  }

  function invalidate() {
    const previous = active;
    active = undefined;
    previous?.abort();
    remembered = '';
    clearChoices(initialMessage);
    controls();
  }

  async function check(knownId) {
    const url = repository.value.trim();
    if (active || !git.checked || !validRepository(url)) return;
    remembered = branch.value || remembered;
    const attempt = new AbortController();
    active = attempt;
    const timer = setTimeout(() => attempt.abort(), 35000);
    clearChoices('Connexion au dépôt…');
    controls();
    try {
      let id = knownId;
      while (active === attempt) {
        const body = new URLSearchParams({ repo_url: url, git_probe_action: id ? 'status' : 'check' });
        if (id) body.set('git_probe', id);
        const response = await consoleFetch(form.action, { method: 'POST', body, signal: attempt.signal });
        if (returningToLogin) return;
        const result = await response.json();
        if (active !== attempt || !git.checked || repository.value.trim() !== url) return;
        status.textContent = result.message;
        if (!response.ok) return;
        if (result.state === 'ready') {
          if (!result.branches.length) return;
          for (const name of result.branches) branch.add(new Option(name, name));
          branch.value = result.branches.includes(remembered) ? remembered : result.default_branch || '';
          branch.disabled = false;
          probe.value = result.id;
          return;
        }
        if (!['pending', 'running'].includes(result.state)) return;
        id = result.id;
        await new Promise(resolve => setTimeout(resolve, 750));
      }
    } catch {
      if (active === attempt && !returningToLogin) {
        status.textContent = 'La vérification n’a pas abouti. Réessayez ou continuez sans Git.';
      }
    } finally {
      clearTimeout(timer);
      if (active === attempt) {
        active = undefined;
        controls();
      }
    }
  }

  repository.addEventListener('input', invalidate);
  git.addEventListener('change', invalidate);
  branch.addEventListener('change', controls);
  form.addEventListener('submit', event => {
    if (event.submitter !== verify) return;
    event.preventDefault();
    check();
  });
  const pendingId = verify.value === 'refresh' ? probe.value : '';
  verify.value = 'check';
  verify.textContent = 'Vérifier le dépôt';
  controls();
  if (pendingId) check(pendingId);
});
