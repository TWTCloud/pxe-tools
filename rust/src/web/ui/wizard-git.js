// SPDX-License-Identifier: LGPL-3.0-only

document.addEventListener('DOMContentLoaded', () => {
  const form = document.querySelector('[data-wizard-git]');
  if (!form) return;
  const {
    git, repo_url: repository, repo_branch: branch, repo_profile: profile,
    git_profile_path: explicitProfile, git_whole_repository: whole, git_probe: probe, git_lookup: verify,
  } = form.elements;
  const status = form.querySelector('#wizard-git-status');
  const privateHelp = form.querySelector('#wizard-git-private');
  const deployKeys = form.querySelector('#wizard-git-deploy-keys');
  const useSsh = form.querySelector('#wizard-git-use-ssh');
  const profileField = form.querySelector('#wizard-git-profiles');
  const wholeField = form.querySelector('#wizard-git-whole');
  const advanced = form.querySelector('#wizard-git-advanced');
  const next = form.querySelector('[data-wizard-next]');
  const nextHint = form.querySelector('[data-wizard-next-hint]');
  const branchPlaceholder = branch.firstElementChild.cloneNode(true);
  const profilePlaceholder = profile.firstElementChild.cloneNode(true);
  const initialMessage = 'Vérifiez le dépôt pour trouver ses profils PXE.';
  let active;

  function validRepository(value) {
    if (value.length > 1024 || /[\s?#]/.test(value)) return false;
    if (/^https:\/\/github\.com\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\/?$/.test(value)) return true;
    if (!value.endsWith('.git')) return false;
    if (/^git@[A-Za-z0-9._-]+:.+\.git$/.test(value)) return true;
    try {
      const { protocol, hostname, username, password, pathname } = new URL(value);
      return hostname && pathname.length > 5 && !password &&
        ((protocol === 'https:' && !username) || (protocol === 'ssh:' && (!username || username === 'git')));
    } catch { return false; }
  }

  function controls() {
    verify.disabled = !git.checked || !validRepository(repository.value.trim()) || Boolean(active);
    const profileChosen = probe.dataset.profileReady === 'yes' && (profile.disabled || profile.value);
    next.disabled = git.checked && (!probe.value || (!profileChosen && (whole.disabled || !whole.checked)));
    if (nextHint) nextHint.hidden = !next.disabled;
  }

  function githubRepository(value) {
    if (!validRepository(value)) return null;
    const match = /^(?:https:\/\/github\.com\/|ssh:\/\/git@github\.com\/|git@github\.com:)([A-Za-z0-9._-]+)\/([A-Za-z0-9._-]+)\/?$/.exec(value);
    if (!match) return null;
    const owner = match[1];
    const name = match[2].replace(/\.git$/, '');
    if (!name || [owner, name].some(part => part === '.' || part === '..')) return null;
    return { ssh: `git@github.com:${owner}/${name}.git`, settings: `https://github.com/${owner}/${name}/settings/keys` };
  }

  function updatePrivateHelp() {
    const value = repository.value.trim();
    const github = githubRepository(value);
    deployKeys.hidden = !github;
    if (github) deployKeys.href = github.settings;
    else deployKeys.removeAttribute('href');
    useSsh.hidden = !github || !value.startsWith('https://');
  }

  function clearResult(message) {
    profile.replaceChildren(profilePlaceholder.cloneNode(true));
    profile.disabled = profileField.hidden = true;
    whole.checked = false;
    whole.disabled = wholeField.hidden = true;
    probe.value = '';
    probe.dataset.profileReady = 'no';
    status.textContent = message;
  }

  function invalidate(repositoryChanged) {
    const previous = active;
    active = undefined;
    previous?.abort();
    if (repositoryChanged) {
      updatePrivateHelp();
      branch.replaceChildren(branchPlaceholder.cloneNode(true));
      branch.disabled = true;
      branch.dataset.default = '';
      explicitProfile.value = '';
    }
    clearResult(initialMessage);
    controls();
  }

  function showResult(result, requested) {
    branch.replaceChildren(branchPlaceholder.cloneNode(true));
    for (const name of result.branches) branch.add(new Option(name, name));
    branch.dataset.default = result.default_branch || '';
    branch.value = result.inspected_branch || requested || '';
    branch.disabled = !result.branches.length;
    if (result.branches.length && !result.inspected_branch) advanced.open = true;

    const profiles = result.profile_state === 'found' ? result.profiles : [];
    probe.dataset.profileReady = profiles.length ? 'yes' : 'no';
    profile.disabled = profileField.hidden = profiles.length < 2;
    if (profiles.length > 1) {
      for (const { name, path } of profiles) {
        const sharedName = profiles.filter(other => other.name === name).length > 1;
        profile.add(new Option(sharedName ? name + ' (' + path + ')' : name, path));
      }
    }
    whole.disabled = wholeField.hidden = !(result.profile_state === 'missing' && result.whole_allowed);
    probe.value = result.id;
  }

  async function check(knownId) {
    const url = repository.value.trim();
    if (active || !git.checked || !validRepository(url)) return;
    const requested = branch.value === branch.dataset.default ? '' : branch.value;
    const attempt = new AbortController();
    const profilePath = explicitProfile.value.trim();
    explicitProfile.value = profilePath;
    active = attempt;
    const timer = setTimeout(() => attempt.abort(), 35000);
    clearResult('Recherche de la branche et des profils PXE…');
    controls();
    try {
      let id = knownId;
      while (active === attempt) {
        const body = new URLSearchParams({ repo_url: url, git_probe_action: id ? 'status' : 'check' });
        if (id) body.set('git_probe', id);
        else {
          if (requested) body.set('repo_branch', requested);
          if (profilePath) body.set('git_profile_path', profilePath);
        }
        const response = await consoleFetch(form.action, { method: 'POST', body, signal: attempt.signal });
        if (returningToLogin) return;
        const result = await response.json();
        if (active !== attempt || !git.checked || repository.value.trim() !== url) return;
        status.textContent = result.message;
        if (!response.ok) return;
        if (result.state === 'ready') {
          showResult(result, requested);
          return;
        }
        if (result.state === 'failed' || result.state === 'ssh_unavailable') {
          privateHelp.open = true;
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

  repository.addEventListener('input', () => invalidate(true));
  useSsh.addEventListener('click', () => {
    const github = githubRepository(repository.value.trim());
    if (!github) return;
    repository.value = github.ssh;
    invalidate(true);
    status.textContent = 'Adresse SSH renseignée. Après avoir ajouté la clé sur GitHub, vérifiez le dépôt.';
    repository.focus();
  });
  git.addEventListener('change', () => invalidate(false));
  branch.addEventListener('change', () => invalidate(false));
  explicitProfile.addEventListener('input', () => invalidate(false));
  profile.addEventListener('change', controls);
  whole.addEventListener('change', controls);
  form.addEventListener('submit', event => {
    if (event.submitter !== verify) return;
    event.preventDefault();
    check();
  });
  const pendingId = verify.value === 'refresh' ? probe.value : '';
  verify.value = 'check';
  verify.textContent = 'Vérifier le dépôt';
  updatePrivateHelp();
  controls();
  if (pendingId) check(pendingId);
});
