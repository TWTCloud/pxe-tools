#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Capture the UI audit matrix with Chromium, using only fresh loopback fixtures."""

import argparse
from contextlib import closing, contextmanager
from datetime import datetime, timezone
import json
from math import ceil, floor
import os
from pathlib import Path
import secrets
from shutil import rmtree, which
import socket
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from urllib.parse import urlparse

from playwright.sync_api import Error, expect, sync_playwright

from seed import PROXMOX_CATALOG_KEY, inventory, seed_proxmox_catalog, seed_proxmox_preparations


VIEWPORTS = {1440: 900, 390: 844}
THEMES = {"light": "clair", "dark": "sombre"}
FIXED_TIME = datetime(2026, 12, 19, 12, tzinfo=timezone.utc)
REFERENCE_ROOT = Path("/tmp/pxe-ui-audit-reference")
REFERENCE_PORTS = (39881, 39882)
SETUP_CODE = "31826574"
USER = "operateur-audit"
DEVICE = "/admin/inventaire/1"
IMAGE_CATALOG = "/settings/images/add"
SEED = Path(__file__).resolve().with_name("seed.py")
REPO = SEED.parents[2]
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
    "49-catalogue-images": IMAGE_CATALOG,
    "50-stockage-iso": "/settings/images/storage",
    "51-import-media": "/settings/images/media",
    "52-import-windows-iso": "/settings/images/media?kind=windows-iso&source=computer",
    "53-import-winpe": "/settings/images/media?kind=winpe",
    "54-import-rhel": "/settings/images/media?kind=rhel9",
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


def ports(preferred=(0, 0)):
    with socket.socket() as http, socket.socket() as https:
        for listener in (http, https):
            listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        http.bind(("127.0.0.1", preferred[0]))
        https.bind(("127.0.0.1", preferred[1]))
        return http.getsockname()[1], https.getsockname()[1]


@contextmanager
def audit_root(reference):
    if reference:
        # Reference captures run in isolated containers. Some screens display resolved
        # directories, so use the same path for each series and refuse existing paths.
        REFERENCE_ROOT.mkdir(mode=0o700)
        try:
            yield REFERENCE_ROOT
        finally:
            rmtree(REFERENCE_ROOT)
    else:
        with TemporaryDirectory(prefix="pxe-ui-audit-", dir="/tmp") as temp:
            yield Path(temp).resolve()


@contextmanager
def console(binary, empty, apt=False, clock_library=None, fixture_repo=REPO):
    reference = clock_library is not None
    with audit_root(reference) as root:
        fixture = root / "fixture"
        fixture_env = os.environ.copy()
        clock_env = {}
        if clock_library is not None:
            clock_env = {"LD_PRELOAD": str(clock_library), "PXE_UI_AUDIT_EPOCH": str(int(FIXED_TIME.timestamp()))}
            fixture_env.update(clock_env)
        command = [sys.executable, str(SEED), str(fixture), "--fixture-repo", str(fixture_repo)]
        subprocess.run(command + (["--empty"] if empty else []), env=fixture_env, check=True)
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
        ], check=True, env=fixture_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        http, https = ports(REFERENCE_PORTS) if reference else ports()
        env = {
            "PATH": os.defpath,
            "TZ": "UTC",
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
            **clock_env,
        }
        if apt:
            # Keep the APT reference idle and leave Ansible installation unqueued.
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("UPDATE settings SET value='off' WHERE key='ansible_enabled'")
                db.execute("INSERT INTO settings(key,value) VALUES('apt_console_auto_check','off')")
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
    def __init__(self, browser, output, origin, width, theme, manifest, fixed_time=None):
        self.output = output
        self.origin = origin
        self.theme = theme
        self.width = width
        self.manifest = manifest
        self.fixed_time = fixed_time
        self.context = browser.new_context(
            viewport={"width": width, "height": VIEWPORTS[width]},
            device_scale_factor=1,
            color_scheme=theme, reduced_motion="reduce", locale="fr-FR", timezone_id="UTC",
            ignore_https_errors=True, service_workers="block", has_touch=width == 390,
        )
        self.context.route("**/*", self.local_only)
        self.page = self.context.new_page()
        self.page.set_default_timeout(6000)
        if fixed_time is not None:
            self.page.clock.set_fixed_time(fixed_time)

    def timestamp(self):
        return (self.fixed_time or datetime.now(timezone.utc)).strftime("%Y-%m-%d %H:%M:%S")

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
        # Keep the initial asynchronous notification update from racing the screenshot.
        self.page.wait_for_function(
            """() => document.querySelector('[data-notification-status]')?.textContent
                        !== 'Chargement des notifications…'"""
        )
        self.page.mouse.move(0, 0)
        # A tab bar only moves when its selected tab leaves it, so it can keep an offset taken while
        # the page was still settling: place it again from the start once the layout is final.
        self.page.evaluate("""async () => {
            const frames = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
            await document.fonts.ready;
            await frames();
            for (const bar of document.querySelectorAll('.catalog-tab-list')) {
                bar.scrollLeft = 0;
                bar.querySelector('[aria-selected="true"]')
                    ?.scrollIntoView({block: 'nearest', inline: 'nearest', behavior: 'instant'});
            }
            window.scrollTo({top: 0, left: 0, behavior: 'instant'});
            await frames();
        }""")
        theme = self.page.locator("html").get_attribute("data-theme")
        if theme is not None:
            assert theme == self.theme, (name, theme, self.theme)
        filename = f"{name}-{self.width}-{THEMES[self.theme]}.png"
        clip = None
        if crop is not None:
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
            db.execute("INSERT INTO init_jobs(job_type,created_at) VALUES('system:factory_reset_wipe',?)",
                       (series.timestamp(),))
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
    series.shot("77-fiche-actions", crop=(page.locator("#diagnostics"), operations))
    page.locator('#materiel details > summary', has_text="Barrettes de mémoire").click()
    page.locator('#materiel details > summary', has_text="Interfaces réseau").click()
    page.locator('#stockage details > summary', has_text="nvme0n1").click()
    page.locator('#stockage details[open] > details > summary', has_text="Partitions").click()
    page.locator('#stockage details > summary', has_text="mmcblk0").click()
    series.shot("78-fiche-materiel-et-partitions")
    series.shot("avant-materiel", crop=(page.locator("#materiel"), page.locator("#diagnostics")))
    for action in ("reboot", "shutdown", "rescue", "rediscover"):
        page.locator(f'a[href="#confirm-{action}"]').click()
        series.shot(f"79-dialogue-{action}", full_page=False)
        page.keyboard.press("Escape")


def overlays(series):
    page = series.page
    series.visit("/settings")
    for target in ("reset-inventory-dialog", "factory-reset-dialog"):
        page.locator(f'a[href="#{target}"]').click()
        series.shot(f"80-{target}", full_page=False)
        page.keyboard.press("Escape")
    series.visit("/admin/inventaire")
    page.locator("[data-notification-bell]").click()
    page.locator("[data-notification-status]").wait_for(state="hidden")
    series.shot("81-notifications", full_page=False)
    page.keyboard.press("Escape")
    page.keyboard.press("Control+k")
    page.locator("#quick-search-query").fill("atelier")
    series.shot("82-recherche-rapide", full_page=False)
    page.keyboard.press("Escape")
    if series.width == 390:
        page.locator(".mobile-toggle").click()
        series.shot("83-navigation-mobile", full_page=False)
        account = page.locator(".drawer-account")
    else:
        account = page.locator(".profile-menu")
    account.locator(":scope > summary").click()
    account.locator(".profile-appearance > summary").click()
    series.shot("95-menu-compte", full_page=False)
    series.visit("/admin/access/users")
    page.locator('a[href="#add-account"]').click()
    series.shot("96-ajout-compte", full_page=False)
    series.visit("/admin/access/users")
    page.locator('a[href="#add-group"]').click()
    series.shot("96-droits-groupe-oidc", full_page=False)
    series.visit("/admin/profile/tokens")
    page.locator('a[href="#create-api-token"]').click()
    series.shot("97-creation-jeton", full_page=False)


def novice_path(series, database, fixture_repo):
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
            "UPDATE machines SET boot_arch='amd64', last_seen_at=?, inventory_json=? WHERE id=?",
            (series.timestamp(), json.dumps(inventory(0x20)), machine),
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
    steps = json.loads((fixture_repo / "server/src/checkpoints.json").read_text(encoding="utf-8"))["install_only"]
    with closing(sqlite3.connect(database)) as db:
        assert db.execute("SELECT status FROM actions WHERE id=?", (action,)).fetchone() == ("pending",)
        with db:
            # No worker runs here: a real one would have sent the requested start by now.
            db.execute(
                "UPDATE init_jobs SET status='success', ended_at=? WHERE job_type=?",
                (series.timestamp(), f"action:reboot:{action}"),
            )
            db.execute("UPDATE actions SET status='running' WHERE id=?", (action,))
            db.execute("UPDATE machines SET status='installing' WHERE id=?", (machine,))
            db.executemany(
                """INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint,created_at)
                   VALUES(?,?,'info',?,?,?)""",
                [(machine, action, step["label"], step["code"], series.timestamp()) for step in steps[:4]],
            )
        series.visit(task_path)
        series.shot("87-installation-simulee-en-cours")
        with db:
            db.execute("UPDATE actions SET status='success', ended_at=? WHERE id=?", (series.timestamp(), action))
            db.execute("UPDATE machines SET status='installed' WHERE id=?", (machine,))
            db.executemany(
                """INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint,created_at)
                   VALUES(?,?,'info',?,?,?)""",
                [(machine, action, step["label"], step["code"], series.timestamp()) for step in steps[4:]],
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


def catalog_shot(series, code, name):
    # The tab initializes from the fragment on a new document.
    if urlparse(series.page.url).path == IMAGE_CATALOG:
        series.page.goto("about:blank")
    series.visit(f"{IMAGE_CATALOG}#catalog-panel-{code}")
    assert series.page.locator(f"#catalog-tab-{code}").get_attribute("aria-selected") == "true", code
    series.shot(name)


def submit_catalog_selection(page, count):
    submit = page.get_by_role("button", name=f"Télécharger la sélection ({count})", exact=True)
    with page.expect_response(
        lambda response: urlparse(response.url).path == IMAGE_CATALOG and response.request.method == "POST"
    ) as review:
        submit.press("Enter")
    assert review.value.status == 200


def rhel_catalog_screens(series):
    catalog_shot(series, "rhel9", "99-catalogue-rhel")
    page = series.page
    table = page.locator('[data-catalog-versions="rhel9"]')
    if not table.count():
        series.visit("/settings/images/rhel")
        series.shot("55-telechargement-rhel")
        return

    token = page.locator('input[name="token"]')
    expect(token).to_have_count(0)
    tab = page.locator("#catalog-tab-rhel9")
    tab.focus()
    tab.press("ArrowRight")
    expect(tab).to_have_attribute("aria-selected", "false")
    page.keyboard.press("ArrowLeft")
    expect(tab).to_be_focused()
    expect(tab).to_have_attribute("aria-selected", "true")
    checkbox = table.get_by_role(
        "checkbox", name="Red Hat Enterprise Linux 9.9 · Intel / AMD 64 bits · 15,1 Go", exact=True,
    )
    expect(table.get_by_role(
        "checkbox", name="Red Hat Enterprise Linux 9.9 · ARM 64 bits · 12,98 Go", exact=True,
    )).to_be_visible()
    checkbox.focus()
    page.keyboard.press("Space")
    expect(checkbox).to_be_checked()
    assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1")
    submit_catalog_selection(page, 1)
    expect(page.get_by_role("heading", name="Préparer les DVD RHEL", exact=True)).to_be_visible()
    expect(token).to_be_visible()
    expect(token).to_have_value("")
    series.shot("55-telechargement-rhel")

    details = page.locator('details[data-rhel-import="9.9-amd64"]')
    source = details.locator('input[name="source"]')
    expect(source).to_be_hidden()
    details.locator(":scope > summary").press("Enter")
    expect(source).to_be_visible()
    assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1")
    series.shot("55-import-dvd-rhel-selectionne")


def windows_catalog_screens(series):
    catalog_shot(series, "windows", "99-catalogue-windows")
    page = series.page
    table = page.locator('[data-catalog-versions="windows"]')
    if not table.count():
        series.visit("/settings/images/media?kind=windows-iso&source=evaluation")
        series.shot("99-windows-server-langue")
        return

    panel = page.locator("#catalog-panel-windows")
    expect(panel.get_by_text(
        "Windows 10 et 11 s’ajoutent depuis un fichier ou un lien direct Microsoft.", exact=False,
    )).to_be_visible()
    expect(panel.locator('a[href="/settings/images/media?kind=windows-iso"]')).to_be_visible()
    expect(table.get_by_text("Non proposée", exact=True)).to_have_count(2)
    expect(page.locator('select[name="language"]')).to_have_count(0)
    versions = ("2025", "2022")
    for version in versions:
        checkbox = table.get_by_role("checkbox", name=f"Windows Server {version} · Intel / AMD 64 bits", exact=True)
        checkbox.press("Space")
        expect(checkbox).to_be_checked()
    assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1")
    submit_catalog_selection(page, len(versions))

    expect(page.get_by_role("heading", name="Préparer Windows Server", exact=True)).to_be_visible()
    language = page.locator('select[name="language"]')
    expect(language).to_have_count(1)
    expect(language).to_be_visible()
    expect(language).to_have_value("fr-fr")
    selected = page.locator('input[type="hidden"][name="version"]')
    assert sorted(selected.evaluate_all("inputs => inputs.map(input => input.value)")) == sorted(versions)
    expect(page.locator('select[name="version"], input[type="url"], input[name="source"]')).to_have_count(0)
    assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1")
    series.shot("99-windows-server-langue")


def catalog_screens(series, database):
    rhel_catalog_screens(series)
    windows_catalog_screens(series)
    # Use the disposable console at the end of the series: simulated media and jobs
    # affect the catalogue captures only.
    with closing(sqlite3.connect(database)) as db:
        with db:
            db.execute("DELETE FROM settings WHERE key=?", (PROXMOX_CATALOG_KEY,))
        catalog_shot(series, "proxmox", "99-catalogue-proxmox-jamais-actualise")
        # Older binaries only cached versions supported by the preparation worker.
        include_incompatible = series.page.locator('[data-catalog-versions="proxmox"]').count() == 1
        with db:
            seed_proxmox_catalog(db, checked=False, unavailable=True)
        catalog_shot(series, "proxmox", "99-catalogue-proxmox-indisponible")
        with db:
            seed_proxmox_catalog(db, checked=True, unavailable=False, include_incompatible=include_incompatible)
            seed_proxmox_preparations(db, database.parent / "http")
        catalog_shot(series, "proxmox", "99-catalogue-proxmox")
        with db:
            seed_proxmox_catalog(db, checked=True, unavailable=True, include_incompatible=include_incompatible)
        catalog_shot(series, "proxmox", "99-catalogue-proxmox-cache")


def run_series(browser, args, manifest, width, theme, empty=False, apt=False):
    with console(args.binary, empty, apt=apt, clock_library=args.clock_library,
                 fixture_repo=args.fixture_repo) as (origin, database):
        fixed_time = FIXED_TIME if args.clock_library is not None else None
        series = Series(browser, args.output, origin, width, theme, manifest, fixed_time=fixed_time)
        try:
            if apt:
                setup(series, capture=False)
                series.capture({"98-mises-a-jour-apt": "/settings/updates"})
                return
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
            novice_path(series, database, args.fixture_repo)
            catalog_screens(series, database)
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
    parser.add_argument("--fixture-repo", type=Path, default=REPO,
                        help="source tree matching the binary, for the SQLite schema and checkpoints")
    apt = parser.add_mutually_exclusive_group()
    apt.add_argument("--linux-apt", action="store_true", help="capture only the APT settings in isolated Linux")
    apt.add_argument("--include-linux-apt", action="store_true", help="include APT settings in the full matrix")
    parser.add_argument("--clock-library", type=Path, help="compiled fixed-clock.c for deterministic Linux captures")
    args = parser.parse_args()
    if (args.linux_apt or args.include_linux_apt or args.clock_library is not None) and sys.platform != "linux":
        parser.error("APT captures and the fixed clock library require Linux")
    if args.clock_library is not None:
        args.clock_library = args.clock_library.resolve(strict=True)
        if not which("lsof"):
            parser.error("reference captures require lsof to verify loopback listeners")
    args.binary = args.binary.resolve(strict=True)
    args.fixture_repo = args.fixture_repo.resolve(strict=True)
    args.output.mkdir()
    manifest = {}
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="chromium", args=[
            "--disable-gpu",
            "--disable-lcd-text",
            "--disable-partial-raster",
            "--disable-skia-runtime-opts",
            "--disable-threaded-animation",
            "--disable-threaded-scrolling",
            "--run-all-compositor-stages-before-draw",
        ])
        for width in args.width or VIEWPORTS:
            for theme in args.theme or THEMES:
                if not args.linux_apt:
                    for empty in (True, False):
                        run_series(browser, args, manifest, width, theme, empty=empty)
                if args.linux_apt or args.include_linux_apt:
                    run_series(browser, args, manifest, width, theme, apt=True)
    print(f"{len(manifest)} PNGs in {args.output}")


if __name__ == "__main__":
    main()
