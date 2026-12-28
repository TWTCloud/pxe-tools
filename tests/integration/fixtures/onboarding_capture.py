#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Serve page bodies obtained through the packaged console's real setup session."""

from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import sys


directory = Path(sys.argv[1])
inventory = (directory / "inventory.html").read_text(encoding="utf-8")
scroll_check = """<script>
window.addEventListener('load', () => {
  const bar = document.querySelector('.masthead');
  const title = document.querySelector('main h1');
  const barStyle = getComputedStyle(bar);
  const gap = parseFloat(barStyle.top);
  const before = getComputedStyle(bar, '::before');
  document.querySelector('main').style.minHeight = '150vh';
  window.scrollTo(0, title.getBoundingClientRect().bottom + scrollY - gap - 5);
  const edge = bar.getBoundingClientRect().top;
  const rect = title.getBoundingClientRect();
  if (gap > 0 && Math.abs(gap - edge) < 1 && rect.top < 0 && rect.bottom > edge) {
    const canvas = getComputedStyle(document.body).backgroundColor;
    if (before.content !== 'none' && parseFloat(before.height) >= edge
        && before.backgroundColor === canvas
        && (before.bottom === '100%' || Math.abs(parseFloat(before.bottom) - bar.clientHeight) < 1)) {
      document.documentElement.dataset.headerScroll = 'pass';
    }
  }
});
</script>"""
(directory / "inventory-scroll.html").write_text(
    inventory.replace("</body>", scroll_check + "</body>"), encoding="utf-8"
)

overview = directory / "overview.html"
overview_check = """<script>
window.addEventListener('load', () => {
  const heading = document.getElementById('overview-first-steps');
  const panel = heading.closest('section');
  const style = getComputedStyle(panel);
  if (parseFloat(style.paddingInlineStart) >= 16 && parseFloat(style.paddingBlockStart) >= 16
      && parseFloat(getComputedStyle(heading).marginBlockStart) === 0) {
    document.documentElement.dataset.firstStepsSpacing = 'pass';
  }
});
</script>"""
overview.write_text(
    overview.read_text(encoding="utf-8").replace("</body>", overview_check + "</body>"),
    encoding="utf-8",
)

network_check = """<script>
window.addEventListener('load', () => {
  const form = document.querySelector('[data-network-form], form:has(#install-network)');
  if (!form) return;
  const expectedRole = EXPECTED_ROLE;
  if (expectedRole !== null) {
    const roles = Array.from(form.querySelectorAll('input[name="role"]'));
    const expectedTitles = [
      'Garder mon DHCP et ajouter le démarrage PXE',
      'Garder mon DHCP déjà configuré pour PXE',
      'Confier le DHCP et le démarrage PXE à TWT Deploy',
      'Tester la console',
    ];
    const titles = roles.map(control => control.closest('label').querySelector('span').firstChild.textContent);
    if (roles.map(control => control.value).join(',') !== 'proxy,external,server,console'
        || roles.find(control => control.checked)?.value !== expectedRole
        || titles.some((title, index) => title !== expectedTitles[index])) return;

    const interfaces = form.querySelector('#network-addresses');
    const mode = form.querySelector('#network-mode');
    const legend = mode.querySelector('legend').getBoundingClientRect();
    const addressHeading = interfaces.getBoundingClientRect();
    const server = form.querySelector('[data-dhcp-server]');
    const detected = Array.from(form.querySelectorAll('.network-address-list input'));
    if (interfaces.textContent !== 'Réseau des appareils à démarrer'
        || detected.some(input => input.type !== (expectedRole === 'server' ? 'radio' : 'checkbox'))
        || Boolean(addressHeading.height) !== (expectedRole !== 'console')
        || Boolean(server.getBoundingClientRect().height) !== (expectedRole === 'server')) return;
    if (expectedRole !== 'console' && (Math.abs(addressHeading.left - legend.left) >= 1
        || addressHeading.top < mode.getBoundingClientRect().bottom + 16)) return;
  } else {
    const network = form.querySelector('#install-network');
    network.value = 'reservation';
    network.dispatchEvent(new Event('change', { bubbles: true }));
    if (network.value !== 'reservation' || !form.querySelector('#install-reserved-ip').offsetHeight) return;
  }
  const root = document.documentElement;
  if (root.scrollWidth > root.clientWidth + 1 || form.scrollWidth > form.clientWidth + 1) return;
  const bodyStyle = getComputedStyle(document.body);
  const panelStyle = getComputedStyle(form.closest('.panel'));
  root.dataset.networkPalette = [bodyStyle.backgroundColor, panelStyle.backgroundColor, panelStyle.color].join('/');
  root.dataset.networkAudit = 'pass';
});
</script>"""

for page, role in {
    "network": "proxy", "network-server": "server", "network-console": "console",
    "network-settings": "server", "assignment": None,
}.items():
    source = directory / f"{page}.html"
    script = network_check.replace("EXPECTED_ROLE", json.dumps(role))
    source.write_text(
        source.read_text(encoding="utf-8").replace("</body>", script + "</body>"),
        encoding="utf-8",
    )

welcome_check = """<script>
window.addEventListener('load', () => {
  const notice = document.querySelector('[data-startup-update]');
  const actions = [...notice.querySelectorAll('a[data-setup-next], button, summary')];
  if (actions.map(action => action.textContent.trim()).join('|') !== EXPECTED_ACTIONS) return;
  if (document.querySelector('[name="code"]')) return;
  const root = document.documentElement;
  if (root.scrollWidth <= root.clientWidth + 1) root.dataset.welcomeAudit = 'pass';
});
</script>"""

for state, actions in {
    "checking": "", "current": "Commencer",
    "unavailable": "Passer|Réessayer", "available": "Passer|Mettre à jour",
}.items():
    source = directory / f"welcome-{state}.html"
    script = welcome_check.replace("EXPECTED_ACTIONS", json.dumps(actions))
    source.write_text(
        source.read_text(encoding="utf-8").replace("</body>", script + "</body>"),
        encoding="utf-8",
    )


step_check = """<script>
window.addEventListener('load', () => {
  const list = document.querySelector('.wizard-steps');
  const stages = [...list.children];
  const labels = stages.map(step => step.firstElementChild.textContent);
  const selected = stages.indexOf(list.querySelector('[aria-current="step"]')) + 1;
  const states = stages.map(step => step.lastElementChild.textContent);
  const expectedStates = stages.map((_, index) =>
    index + 1 < EXPECTED_STEP ? 'Terminée' : index + 1 === EXPECTED_STEP ? 'En cours' : 'À venir');
  const root = document.documentElement;
  if (labels.join('|') !== 'Code|Compte|Réseau PXE|Options|Vérification'
      || states.join('|') !== expectedStates.join('|')
      || selected !== EXPECTED_STEP || !list.getAttribute('aria-label').endsWith(`Étape ${selected} sur 5`)
      || root.scrollWidth > root.clientWidth + 1
      || stages.some(item => item.clientWidth && item.scrollWidth > item.clientWidth + 1)) return;
  if (selected === 5 && document.querySelector('.wizard-main a')) return;
  if (selected === 2) {
    const show = list.querySelector('a');
    const password = document.querySelector('#setup-password');
    const confirmation = document.querySelector('#setup-confirm');
    const toggle = document.querySelector('[aria-controls="setup-password"]');
    const confirmToggle = document.querySelector('[aria-controls="setup-confirm"]');
    if (getComputedStyle(show).textDecorationLine !== 'none' || toggle.hidden || confirmToggle.hidden) return;
    toggle.click();
    const independentlyVisible = password.type === 'text' && confirmation.type === 'password';
    toggle.click();
    confirmToggle.click();
    const independentlyMasked = password.type === 'password' && confirmation.type === 'text';
    confirmToggle.click();
    if (!independentlyVisible || !independentlyMasked || confirmation.type !== 'password') return;
  }
  if (selected === 4) {
    const git = document.querySelector('#wizard-git');
    const gitFields = document.querySelector('.wizard-git-fields');
    if (!git.checked && gitFields.getClientRects().length) return;
  }
  root.dataset.wizardOrder = 'pass';
  const rects = stages.map(step => step.getBoundingClientRect());
  const widths = rects.map(rect => rect.width);
  const gaps = rects.slice(1).map((next, index) => next.left - rects[index].right);
  const styles = stages.map(step => getComputedStyle(step));
  const activeColor = styles[selected - 1].borderTopColor;
  if (Math.min(...widths) <= 0 || Math.max(...widths) - Math.min(...widths) > 1
      || Math.min(...gaps) <= 0 || Math.max(...gaps) - Math.min(...gaps) > 1
      || styles.some(style => style.borderTopWidth !== '3px' || style.borderTopStyle !== 'solid')
      || styles.filter(style => style.borderTopColor === activeColor).length !== 1) return;
  root.dataset.wizardTracks = 'pass';
});
</script>"""

for page, step in {
    "code": 1, "account": 2, "network": 3, "network-server": 3, "network-console": 3,
    "options": 4, "review": 5,
}.items():
    source = directory / f"{page}.html"
    script = step_check.replace("EXPECTED_STEP", str(step))
    source.write_text(
        source.read_text(encoding="utf-8").replace("</body>", script + "</body>"),
        encoding="utf-8",
    )


images_check = """<script>
window.addEventListener('load', () => {
  const root = document.documentElement;
  const desktop = matchMedia('(min-width: 1000px)').matches;
  const library = document.querySelector('.image-list--library');
  if (root.scrollWidth > root.clientWidth + 1) return;
  if (library) {
    const headings = library.querySelector('.image-column-head');
    if (Boolean(headings.getClientRects().length) !== desktop
        || [...document.querySelectorAll('.image-card img')].some(image => !image.naturalWidth)) return;
  } else {
    const summary = document.querySelector('.windows-task-panel .job-summary').getBoundingClientRect();
    const journal = document.querySelector('#job-journal').getBoundingClientRect();
    const shortcut = document.querySelector('.windows-journal-link');
    if (desktop ? journal.left <= summary.right || Math.abs(journal.top - summary.top) > 1
                : journal.top <= summary.bottom) return;
    if (Boolean(shortcut.getClientRects().length) === desktop
        || !document.querySelector('#job-journal pre').textContent.includes('UTC')) return;
  }
  root.dataset.imagesAudit = 'pass';
});
</script>"""

for page in ("images-library", "windows-progress", "windows-failure"):
    source = directory / f"{page}.html"
    source.write_text(
        source.read_text(encoding="utf-8").replace("</body>", images_check + "</body>"),
        encoding="utf-8",
    )


class OnboardingCaptureHandler(SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/init/update-status":
            # Keep the packaged loading state visible without keeping the browser
            # capture open for the duration of the polling loop.
            content = (directory / "welcome-pending-fragment.html").read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(content)))
            self.end_headers()
            self.wfile.write(content)
            return
        super().do_GET()


handler = partial(OnboardingCaptureHandler, directory=directory)
with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
    print(server.server_port, flush=True)
    server.serve_forever()
