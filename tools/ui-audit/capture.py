#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Capture the UI audit matrix with Chromium, using only fresh loopback fixtures."""

import argparse
from contextlib import closing, contextmanager
import json
from math import ceil, floor
import os
from pathlib import Path
import secrets
from shutil import which
import socket
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from urllib.parse import urlparse

from playwright.sync_api import Error, sync_playwright

from seed import inventory


VIEWPORTS = {1440: 900, 390: 844}
THEMES = {"light": "clair", "dark": "sombre"}
SETUP_CODE = "31826574"
USER = "operateur-audit"
DEVICE = "/admin/inventaire/1"
SEED = Path(__file__).with_name("seed.py")
SCREENS = {
    "20-vue-ensemble": "/overview",
    "21-inventaire": "/admin/inventaire",
    "22-ajouter-appareil": "/admin/inventaire/new",
    "23-fiche": DEVICE,
    "24-fiche-sans-nom": "/admin/inventaire/3",
    "25-fiche-inconnue": "/admin/inventaire/13",
    "26-choix-systeme": f"{DEVICE}/deploy",
    "27-installation-guidee-bloquee": f"{DEVICE}/install",
    "28-installation-avancee": f"{DEVICE}/install/advanced",
    "29-installation-linux": f"{DEVICE}/install/linux?system=ubuntu",
    "30-installation-windows-sans-inventaire": "/admin/inventaire/2/install/windows",
    "30-installation-windows": f"{DEVICE}/install/windows",
    "31-effacement": f"{DEVICE}/wipe-disks",
    "32-diagnostic": f"{DEVICE}/disktest",
    "33-correction-etat": f"{DEVICE}#settings",
    "34-deploiement-groupe": "/admin/inventaire/bulk",
    "35-suppression-groupee": "/admin/inventaire/bulk-delete",
    "36-activite": "/activity",
    "37-installations": "/installations",
    "38-activite-appareil": f"/activity?appareil=1",
    "39-suivi-attente": "/tasks/4",
    "40-suivi-en-cours": "/tasks/5",
    "41-suivi-termine": "/tasks/6",
    "42-suivi-echec": "/tasks/8",
    "43-suivi-effacement": "/tasks/9",
    "44-suivi-diagnostic": "/tasks/11",
    "45-taches": "/jobs",
    "46-tache": "/jobs/1",
    "46-tache-echec": "/jobs/3",
    "47-images": "/settings/images",
    "48-transferts": "/settings/images?view=transfers",
    "49-catalogue-images": "/settings/images/add",
    "50-stockage-iso": "/settings/images/storage",
    "51-import-media": "/settings/images/media",
    "52-import-windows-iso": "/settings/images/media?kind=windows-iso&source=computer",
    "53-import-winpe": "/settings/images/media?kind=winpe",
    "54-import-rhel": "/settings/images/media?kind=rhel9",
    "55-telechargement-rhel": "/settings/images/rhel",
    "56-modeles": "/presets",
    "57-nouveau-modele": "/presets/new",
    "58-nouveau-modele-debian": "/presets/new/debian",
    "59-nouveau-modele-windows": "/presets/new/windows",
    "60-import-modele": "/presets/import",
    "61-modele": "/presets/1",
    "62-dupliquer-modele": "/presets/1/duplicate",
    "63-modele-options": "/presets/1/options",
    "64-parametres": "/settings",
    "65-reseau": "/settings/network",
    "66-ipxe": "/settings/ipxe",
    "67-ansible": "/settings/ansible",
    "68-console": "/settings/console",
    "69-certificats": "/admin/certificates",
    "70-windows-winpe": "/settings/windows",
    "71-comptes": "/admin/access/users",
    "72-jetons": "/admin/access/tokens",
    "73-mon-compte": "/admin/profile",
    "74-mes-jetons": "/admin/profile/tokens",
    "75-introuvable": "/page-audit-inexistante",
    "76-fiche-introuvable": "/admin/inventaire/99999",
    "90-fiche-installation-en-cours": "/admin/inventaire/5",
    "91-installation-details": "/installations/5",
    "92-effacement-details": "/wipes/9",
    "93-diagnostic-details": "/disktests/11",
    "94-modele-windows": "/presets/5",
}
EMPTY_SCREENS = {
    "11-vue-ensemble-vide": "/overview",
    "12-inventaire-vide": "/admin/inventaire",
    "13-activite-vide": "/activity",
    "14-taches-premier-demarrage": "/jobs",
    "15-images-vides": "/settings/images",
    "16-transferts-vides": "/settings/images?view=transfers",
    "17-modeles-vides": "/presets",
}


def ports():
    with socket.socket() as http, socket.socket() as https:
        http.bind(("127.0.0.1", 0))
        https.bind(("127.0.0.1", 0))
        return http.getsockname()[1], https.getsockname()[1]


@contextmanager
def console(binary, empty, apt=False):
    with TemporaryDirectory(prefix="pxe-ui-audit-", dir="/tmp") as temp:
        root = Path(temp).resolve()
        fixture = root / "fixture"
        command = [sys.executable, str(SEED), str(fixture)]
        subprocess.run(command + (["--empty"] if empty else []), check=True)
        database = fixture / "pxe-tools.sqlite"
        for directory in ("credentials", "sessions", "tftp", "playbooks", "tls-import", "vault"):
            (root / directory).mkdir(mode=0o700)
        credentials = root / "credentials"
        (credentials / "setup-code").write_text(SETUP_CODE + "\n")
        master = root / "master.key"
        master.write_bytes(secrets.token_bytes(32))
        master.chmod(0o600)
        subprocess.run([
            "openssl", "req", "-x509", "-nodes", "-newkey", "rsa:2048", "-days", "1",
            "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
            "-keyout", str(credentials / "key.pem"), "-out", str(credentials / "cert.pem"),
        ], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        http, https = ports()
        env = {
            "PATH": os.defpath,
            "AUTH_MODE": "local",
            "CREDENTIALS_DIRECTORY": str(credentials),
            "HTTP_ROOT": str(fixture / "http"),
            "TFTP_ROOT": str(root / "tftp"),
            "PXE_DB_DRIVER": "sqlite",
            "PXE_DB_PATH": str(fixture / "pxe-tools.sqlite"),
            "PXE_SETUP_DATA_ROOT": str(fixture),
            "PXE_ADMIN_BIND": "127.0.0.1",
            "PXE_HTTP_PORT": str(http),
            "PXE_HTTPS_PORT": str(https),
            "PXE_TLS_IMPORT_DIR": str(root / "tls-import"),
            "PXE_SESSION_DIR": str(root / "sessions"),
            "PXE_MASTER_KEY_PATH": str(master),
            "PXE_VAULT_UNLOCK_DIR": str(root / "vault"),
            "ANSIBLE_WORKDIR": str(root / "playbooks"),
        }
        if apt:
            # Keep the APT-only setup from queuing an Ansible module installation.
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("UPDATE settings SET value='off' WHERE key='ansible_enabled'")
            env.update(PXE_APT_CONSOLE_UPDATES="1", PXE_SERVICE_MANAGER="systemd")
        elif not empty:
            secret = credentials / "demo-oidc"
            secret.write_text("audit-fictif")
            secret.chmod(0o600)
            env.update(
                AUTH_OIDC_PROVIDERS="demo", AUTH_OIDC_DEMO_ISSUER="http://127.0.0.1:1",
                AUTH_OIDC_DEMO_CLIENT_ID="audit-console", AUTH_OIDC_DEMO_CLIENT_SECRET_FILE=str(secret),
                AUTH_OIDC_DEMO_LABEL="Identité de démonstration", AUTH_OIDC_DEMO_GROUPS_CLAIM="groups",
            )
        with (root / "server.log").open("w+") as log:
            proc = subprocess.Popen([binary, "--serve-guided", fixture / "db.conf"],
                                    env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                for _ in range(100):
                    if proc.poll() is not None:
                        break
                    try:
                        with socket.create_connection(("127.0.0.1", https), timeout=0.1):
                            break
                    except OSError:
                        time.sleep(0.1)
                else:
                    raise RuntimeError("HTTPS did not start")
                if proc.poll() is not None:
                    log.seek(0)
                    raise RuntimeError(log.read())
                if which("lsof"):
                    listening = subprocess.check_output(
                        ["lsof", "-Fan", "-a", "-nP", "-p", str(proc.pid), "-iTCP", "-sTCP:LISTEN"],
                        text=True,
                    )
                    addresses = {line[1:] for line in listening.splitlines() if line.startswith("n")}
                    assert addresses == {f"127.0.0.1:{port}" for port in (http, https)}, addresses
                yield f"https://127.0.0.1:{https}", database
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


class Series:
    def __init__(self, browser, output, origin, width, theme, manifest):
        self.output = output
        self.origin = origin
        self.theme = theme
        self.width = width
        self.manifest = manifest
        self.context = browser.new_context(
            viewport={"width": width, "height": VIEWPORTS[width]},
            color_scheme=theme, reduced_motion="reduce", locale="fr-FR", timezone_id="UTC",
            ignore_https_errors=True, service_workers="block", has_touch=width == 390,
        )
        self.context.route("**/*", self.local_only)
        self.page = self.context.new_page()
        self.page.set_default_timeout(6000)

    def local_only(self, route):
        if route.request.url.startswith(self.origin + "/"):
            route.continue_()
        else:
            route.abort()

    def visit(self, path, status=200):
        response = self.page.goto(self.origin + path, wait_until="load")
        assert response.status == status, (path, response.status, status)
        assert urlparse(self.page.url).path == urlparse(path).path, (path, self.page.url)

    def shot(self, name, *, full_page=True, crop=None):
        self.page.evaluate("document.fonts.ready")
        theme = self.page.locator("html").get_attribute("data-theme")
        if theme is not None:
            assert theme == self.theme, (name, theme, self.theme)
        filename = f"{name}-{self.width}-{THEMES[self.theme]}.png"
        clip = None
        if crop is not None:
            self.page.evaluate("window.scrollTo(0, 0)")
            main = self.page.locator("main").bounding_box()
            first, last = (locator.bounding_box() for locator in crop)
            top = max(0, floor(first["y"]) - 12)
            bottom = min(self.page.evaluate("document.documentElement.scrollHeight"), ceil(last["y"] + last["height"]) + 12)
            clip = {"x": floor(main["x"]), "y": top, "width": floor(main["width"]), "height": bottom - top}
        self.page.screenshot(path=self.output / filename, full_page=full_page, animations="disabled", clip=clip)
        entry = self.page.evaluate("""() => ({
            path: location.pathname + location.search + location.hash,
            title: document.querySelector('h1')?.textContent || document.body.innerText.trim(),
            width: document.documentElement.scrollWidth,
            height: document.documentElement.scrollHeight,
        })""")
        if clip is not None:
            entry["clip"] = clip
        if name == "23-fiche":
            entry["actions"] = device_actions(self.page)
        if name == "78-fiche-materiel-et-partitions":
            entry["partitions"] = self.page.evaluate("""() => {
                const region = document.querySelector('#stockage [aria-label="Partitions"]');
                const lines = cell => {
                    const node = cell.firstChild;
                    const range = document.createRange();
                    const rows = new Map();
                    for (let index = 0; index < node.length; index += 1) {
                        range.setStart(node, index);
                        range.setEnd(node, index + 1);
                        const y = range.getBoundingClientRect().y;
                        rows.set(y, (rows.get(y) || '') + node.data[index]);
                    }
                    return [...rows.values()];
                };
                return {visible: region.clientWidth, table: region.scrollWidth,
                        headings: [...region.querySelectorAll('th')].map(lines),
                        firstRow: [...region.querySelector('tbody tr').cells].map(lines)};
            }""")
        self.manifest[filename] = entry
        (self.output / "index-captures.json").write_text(
            json.dumps(self.manifest, ensure_ascii=False, indent=2) + "\n"
        )

    def capture(self, screens):
        for name, path in screens.items():
            expected = {
                "30-installation-windows-sans-inventaire": 409,
                "75-introuvable": 404,
                "76-fiche-introuvable": 404,
            }.get(name, 200)
            self.visit(path, expected)
            if name == "33-correction-etat":
                self.page.locator("#settings > summary").click()
            if name == "30-installation-windows":
                self.page.locator('select[name="preset"]').select_option("5")
                self.page.locator('input[name="setup_mode"][value="unattended"]').check()
            self.shot(name)


def setup(series, capture):
    page = series.page
    shot = series.shot if capture else lambda _: None
    password = secrets.token_urlsafe(18)
    series.visit("/init/welcome")
    shot("01-assistant-accueil")
    series.visit("/init/code")
    shot("02-assistant-code")
    if capture:
        page.locator('[name="code"]').fill("00000000")
        page.locator('form[action="/init/code"] button[type="submit"]').click()
        shot("03-assistant-code-erreur")
    page.locator('[name="code"]').fill(SETUP_CODE)
    page.locator('form[action="/init/code"] button[type="submit"]').click()
    page.wait_for_url("**/init/admin")
    shot("04-assistant-compte")
    page.locator('[name="username"]').fill(USER)
    page.locator('[name="password"]').fill(password)
    page.locator('[name="password_confirm"]').fill(password)
    page.locator('form[action="/init/admin"] button[type="submit"]').click()
    series.visit("/init/network")
    shot("05-assistant-reseau")
    page.locator('[name="role"][value="console"]').check()
    page.locator('form[action="/init/network"] button[type="submit"]').click()
    page.wait_for_url("**/init/options")
    shot("06-assistant-options")
    page.locator('[name="skip_options"]').click()
    page.wait_for_url("**/init/done")
    shot("07-assistant-verification")
    page.locator('button[name="confirmation"]').click()
    page.wait_for_url("**/overview?setup=complete")
    return password


def login(series, password):
    series.context.clear_cookies()
    series.visit("/login")
    series.shot("08-connexion")
    page = series.page
    form = page.locator('form[action="/login"]')
    form.locator('[name="username"]').fill(USER)
    form.locator('[name="password"]').fill("mot-de-passe-invalide-audit")
    form.locator('button[type="submit"]').click()
    series.shot("09-connexion-erreur")
    form.locator('[name="username"]').fill(USER)
    form.locator('[name="password"]').fill(password)
    form.locator('button[type="submit"]').click()
    page.wait_for_url("**/overview")


def reset_states(series, database):
    with closing(sqlite3.connect(database)) as db:
        with db:
            db.execute("INSERT INTO init_jobs(job_type) VALUES('system:factory_reset_wipe')")
        series.visit("/init")
        series.shot("10-reinitialisation-en-cours")
        with db:
            db.execute("UPDATE init_jobs SET status='failed' WHERE job_type='system:factory_reset_wipe'")
        series.visit("/init")
        series.shot("10-reinitialisation-en-echec")
        with db:
            db.execute("DELETE FROM init_jobs WHERE job_type='system:factory_reset_wipe'")


def device_actions(page):
    return page.locator("main").evaluate("""main => {
        const appearance = node => {
            const style = getComputedStyle(node);
            return {background: style.backgroundColor, color: style.color,
                    weight: style.fontWeight, size: style.fontSize};
        };
        const primary = main.querySelector('.device-actions a.button:not(.button--quiet)');
        const background = appearance(primary).background;
        const visibleActions = [...main.querySelectorAll('button, a.button')].filter(node =>
            node.checkVisibility({opacityProperty: true, visibilityProperty: true}) &&
            !node.closest('details:not([open]), dialog:not([open])')
        );
        const ansible = main.querySelector('#ansible');
        const ansibleForms = main.querySelectorAll('form[action*="/ansible/"], form[action$="/auto-deploy"]');
        return {
            primary: visibleActions.filter(node => appearance(node).background === background).map(node =>
                ({label: node.textContent.trim(), ...appearance(node)})
            ),
            ansibleInPanel: !!ansible.closest('.panel'),
            ansibleFormsInPanel: [...ansibleForms].filter(form => form.closest('.panel')).length,
            ansibleForms: ansibleForms.length,
        };
    }""")


def device_details(series):
    page = series.page
    series.visit(DEVICE)
    series.shot("77-fiche-premier-ecran", full_page=False)
    series.shot("avant-fiche", crop=(page.locator("main h1"), page.locator("#suivi")))
    operations = page.locator("#operations")
    series.shot("avant-actions", crop=(operations, operations))
    series.shot("avant-ansible", crop=(page.locator("#ansible"), page.locator(f'form[action="{DEVICE}/auto-deploy"]')))
    correction = page.locator("#settings > summary")
    removal = page.locator('.device-detail > details:has(input[name="_method"][value="DELETE"])')
    correction.click()
    removal.locator("summary").click()
    series.shot("avant-reglages", crop=(page.get_by_role("heading", name="Notes", exact=True), removal))
    correction.click()
    removal.locator("summary").click()
    boot_log = page.locator("#demarrages details > summary")
    boot_log.click()
    series.shot("avant-historique", crop=(page.locator("#demarrages"), page.locator("#evenements")))
    boot_log.click()
    page.locator("#operations").evaluate("node => node.scrollIntoView()")
    series.shot("77-fiche-actions", full_page=False)
    page.evaluate("window.scrollTo(0, 0)")
    page.locator('#materiel details > summary', has_text="Barrettes de mémoire").click()
    page.locator('#materiel details > summary', has_text="Interfaces réseau").click()
    page.locator('#stockage details > summary', has_text="nvme0n1").click()
    page.locator('#stockage details[open] > details > summary', has_text="Partitions").click()
    page.locator('#stockage details > summary', has_text="mmcblk0").click()
    series.shot("78-fiche-materiel-et-partitions")
    series.shot("avant-materiel", crop=(page.locator("#materiel"), page.locator("#diagnostics")))
    for action in ("reboot", "shutdown", "rescue", "rediscover"):
        page.locator(f'a[href="#confirm-{action}"]').click()
        series.shot(f"79-dialogue-{action}")
        page.keyboard.press("Escape")


def overlays(series):
    page = series.page
    series.visit("/settings")
    for target in ("reset-inventory-dialog", "factory-reset-dialog"):
        page.locator(f'a[href="#{target}"]').click()
        series.shot(f"80-{target}")
        page.keyboard.press("Escape")
    series.visit("/admin/inventaire")
    page.locator("[data-notification-bell]").click()
    page.locator("[data-notification-status]").wait_for(state="hidden")
    series.shot("81-notifications")
    page.keyboard.press("Escape")
    page.keyboard.press("Control+k")
    page.locator("#quick-search-query").fill("atelier")
    series.shot("82-recherche-rapide")
    page.keyboard.press("Escape")
    if series.width == 390:
        page.locator(".mobile-toggle").click()
        series.shot("83-navigation-mobile")
        account = page.locator(".drawer-account")
    else:
        account = page.locator(".profile-menu")
    account.locator(":scope > summary").click()
    account.locator(".profile-appearance > summary").click()
    series.shot("95-menu-compte")
    series.visit("/admin/access/users")
    page.locator('a[href="#add-account"]').click()
    series.shot("96-ajout-compte")
    series.visit("/admin/access/users")
    page.locator('a[href="#add-group"]').click()
    series.shot("96-droits-groupe-oidc")
    series.visit("/admin/profile/tokens")
    page.locator('a[href="#create-api-token"]').click()
    series.shot("97-creation-jeton")


def novice_path(series, database):
    page = series.page
    series.visit("/admin/inventaire/new")
    page.locator("#device-mac").fill("02:00:00:00:00")
    page.get_by_role("button", name="Ajouter l’appareil").click()
    assert "Adresse MAC invalide" in page.locator("body").inner_text()
    series.shot("84-ajout-mac-invalide")
    series.visit("/admin/inventaire/new")
    page.locator("#device-mac").fill("02:00:00:00:00:20")
    page.locator("#device-hostname").fill("atelier-neuf")
    page.get_by_role("button", name="Ajouter l’appareil").click()
    assert page.get_by_role("heading", name="atelier-neuf").is_visible()
    new_device = urlparse(page.url).path
    machine = int(new_device.rsplit("/", 1)[1])
    series.shot("84-fiche-nouvel-appareil")

    # Arm UI prerequisites only after the server has bound to loopback. The fixture has
    # no PXE address, and no process executes the queued operations.
    with closing(sqlite3.connect(database)) as db, db:
        db.execute("UPDATE settings SET value='on' WHERE key='pxe_enabled'")
        # Stand in for the first inventory report of the device just registered in the browser.
        db.execute(
            "UPDATE machines SET boot_arch='amd64', last_seen_at=CURRENT_TIMESTAMP, inventory_json=? WHERE id=?",
            (json.dumps(inventory(0x20)), machine),
        )
    series.visit(new_device)
    series.shot("84-fiche-premier-inventaire")

    series.visit(f"{DEVICE}/install/advanced")
    page.locator("#review-image").select_option("1")
    page.locator("#review-preset").select_option("2")
    page.get_by_role("button", name="Vérifier l’installation").click()
    assert "AUDIT-NVME-01" in page.locator("main").inner_text()
    series.shot("28-revue-installation-avancee")

    series.visit("/admin/inventaire/bulk")
    page.locator('[name="preset_id"]').select_option("2")
    page.locator('input[name="machine_ids[]"][value="1"]').check()
    page.locator('input[name="machine_ids[]"][value="2"]').check()
    page.get_by_role("button", name="Vérifier les cibles").click()
    series.shot("34-revue-deploiement-groupe")

    def install_form(hostname):
        series.visit(f"{new_device}/install")
        page.locator("#install-disk").select_option("/dev/nvme0n1:AUDIT-NVME-32")
        page.locator("#install-image").select_option("1")
        page.locator("#install-preset").select_option("1")
        page.locator('[name="confirm"]').check()
        page.locator("#install-hostname").fill(hostname)

    install_form("Atelier avec espaces")
    page.get_by_role("button", name="Programmer l’installation").click()
    assert page.locator("#install-hostname").get_attribute("aria-invalid") == "true"
    assert page.locator("#install-disk").input_value().endswith(":AUDIT-NVME-32")
    assert not page.locator('[name="confirm"]').is_checked()
    series.shot("85-installation-nom-invalide")
    install_form("atelier-neuf")
    series.shot("86-installation-prete")
    page.get_by_role("button", name="Programmer l’installation").click()
    page.wait_for_url("**/tasks/*")
    task_path = urlparse(page.url).path
    action = int(task_path.rsplit("/", 1)[1])
    series.shot("87-suivi-apres-programmation")
    series.visit(new_device)
    assert page.get_by_role("link", name="Voir le suivi").is_visible()
    series.shot("87-fiche-installation-programmee")

    # Advance only the disposable database, with the same checkpoints a real run would report.
    steps = json.loads((SEED.parents[2] / "server/src/checkpoints.json").read_text())["install_only"]
    with closing(sqlite3.connect(database)) as db:
        assert db.execute("SELECT status FROM actions WHERE id=?", (action,)).fetchone() == ("pending",)
        with db:
            db.execute("UPDATE actions SET status='running' WHERE id=?", (action,))
            db.execute("UPDATE machines SET status='installing' WHERE id=?", (machine,))
            db.executemany(
                "INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint) VALUES(?,?,'info',?,?)",
                [(machine, action, step["label"], step["code"]) for step in steps[:4]],
            )
        series.visit(task_path)
        series.shot("87-installation-simulee-en-cours")
        with db:
            db.execute("UPDATE actions SET status='success', ended_at=CURRENT_TIMESTAMP WHERE id=?", (action,))
            db.execute("UPDATE machines SET status='installed' WHERE id=?", (machine,))
            db.executemany(
                "INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint) VALUES(?,?,'info',?,?)",
                [(machine, action, step["label"], step["code"]) for step in steps[4:]],
            )
        series.visit(task_path)
        series.shot("87-installation-simulee-terminee")

    series.visit(f"{new_device}/wipe-disks")
    page.locator('input[name="targets[]"][value="/dev/sda:AUDIT-SATA-32"]').check()
    page.locator("#wipe-confirm").fill("effacer")
    page.get_by_role("button", name="Programmer l’effacement").click()
    series.shot("88-effacement-confirmation-invalide")
    page.locator("#wipe-confirm").fill("EFFACER")
    page.get_by_role("button", name="Programmer l’effacement").click()
    page.wait_for_url("**/tasks/*")
    series.shot("89-suivi-apres-programmation-effacement")
    with closing(sqlite3.connect(database)) as db:
        assert db.execute(
            "SELECT status FROM actions WHERE machine_id=? AND type='wipe_only'", (machine,),
        ).fetchone() == ("pending",)
        disks, = db.execute("SELECT disks_json FROM wipes WHERE machine_id=?", (machine,)).fetchone()
        assert [disk["name"] for disk in json.loads(disks)] == ["/dev/sda"]


def run_series(browser, args, manifest, width, theme, empty):
    with console(args.binary, empty) as (origin, database):
        series = Series(browser, args.output, origin, width, theme, manifest)
        try:
            if empty:
                reset_states(series, database)
            password = setup(series, capture=empty)
            if empty:
                series.capture(EMPTY_SCREENS)
                login(series, password)
                return
            with closing(sqlite3.connect(database)) as db:
                assert db.execute("SELECT value FROM settings WHERE key='ansible_enabled'").fetchone() == ("on",)
            device_details(series)
            series.capture(SCREENS)
            overlays(series)
            novice_path(series, database)
        except (Error, AssertionError) as error:
            path = urlparse(series.page.url).path
            raise RuntimeError(f"{width}px, {theme}, {path}: {error}") from error
        finally:
            series.context.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new folder for local PNGs")
    parser.add_argument("--width", type=int, choices=VIEWPORTS, action="append")
    parser.add_argument("--theme", choices=THEMES, action="append")
    parser.add_argument("--linux-apt", action="store_true", help="capture the APT settings in isolated Linux")
    args = parser.parse_args()
    if args.linux_apt and sys.platform != "linux":
        parser.error("--linux-apt requires Linux")
    args.binary = args.binary.resolve(strict=True)
    args.output.mkdir()
    manifest = {}
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="chromium")
        for width in args.width or VIEWPORTS:
            for theme in args.theme or THEMES:
                if args.linux_apt:
                    with console(args.binary, empty=False, apt=True) as (origin, _):
                        series = Series(browser, args.output, origin, width, theme, manifest)
                        setup(series, capture=False)
                        series.capture({"98-mises-a-jour-apt": "/settings/updates"})
                        series.context.close()
                else:
                    for empty in (True, False):
                        run_series(browser, args, manifest, width, theme, empty)
    print(f"{len(manifest)} PNGs in {args.output}")


if __name__ == "__main__":
    main()
