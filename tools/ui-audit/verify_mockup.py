#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Vérifie les liens, le rendu et les commandes de la fiche en file:// avec Chromium."""

import argparse
from collections import deque
import json
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlencode, urlsplit, urlunsplit
from urllib.request import url2pathname

from playwright.sync_api import Error, expect, sync_playwright


ROOT = Path(__file__).resolve().parents[2] / "docs/maquettes/console-2026-12"
VIEWPORTS = ((1440, 900), (390, 844))
THEMES = {"light": "dark", "dark": "light"}
LINKS = "a[href], area[href]"
COMPARISON_LINKS = {
    "fiche": {
        "appareil.html#apercu", "appareil.html?installation=programmee#suivi-appareil",
        "appareil.html?installation=atelier-01#suivi-appareil",
        "appareil.html?instruction=arret#suivi-appareil", "installation.html", "activite.html",
    },
    "materiel": {
        "appareil.html#materiel", "appareil.html#stockage",
        "appareil.html#historique-diagnostics", "appareil.html#inventaire-brut",
        "appareil.html?diagnostic=termine#historique-diagnostics",
    },
    "actions": {
        "appareil.html#actions", "appareil.html?recuperation=active#actions",
        "diagnostic.html", "appareil.html?diagnostic=actif#diagnostics", "effacement.html",
    },
    "reglages": {
        "appareil.html#notes-appareil", "appareil.html#demarrage",
        "appareil.html?reservation=active#reservation-dhcp", "appareil.html#corriger-suivi",
        "appareil.html#supprimer-appareil",
    },
    "ansible": {"appareil.html#ansible", "appareil.html?ansible=desactive#ansible"},
    "historique": {
        "appareil.html#demarrages-reseau", "appareil.html#menus-grub",
        "appareil.html#evenements", "activite.html",
    },
}


def local_path(root, url):
    parts = urlsplit(url)
    if parts.scheme != "file" or parts.netloc:
        raise ValueError(f"Adresse externe {url}")
    path = Path(url2pathname(parts.path)).resolve()
    if not path.is_relative_to(root):
        raise ValueError(f"Adresse hors de la maquette {url}")
    return path


def restrict_request(root, route, errors):
    try:
        local_path(root, route.request.url)
    except ValueError as error:
        errors.append(str(error))
        route.abort()
    else:
        route.continue_()


def show(page, url):
    response = page.goto(url, wait_until="load")
    # Une navigation dans la même page peut seulement modifier le fragment.
    if response is not None and not response.ok:
        raise ValueError(f"Chargement de {url}, HTTP {response.status}")


def check_view(page, root, theme, decoded, fragment="", automatic=False):
    page.evaluate("for (const image of document.images) image.loading = 'eager'")
    page.wait_for_function("[...document.images].every(image => image.complete)")
    view = page.evaluate("""fragment => {
        const anchor = document.getElementById(fragment);
        const root = document.documentElement;
        return {
            scheme: getComputedStyle(root).colorScheme,
            overflow: root.scrollWidth - root.clientWidth,
            anchor: !fragment || anchor !== null,
            tabHidden: anchor?.closest('[role=tabpanel]') && !anchor.checkVisibility(),
            images: [...document.images].map(image => [image.currentSrc || image.src, image.naturalWidth])
        };
    }""", fragment)
    allowed_schemes = {theme, "light dark"} if automatic else {theme}
    if view["scheme"] not in allowed_schemes:
        raise ValueError(f"Thème calculé {view['scheme']}, attendu {theme}")
    if view["overflow"] > 1:
        raise ValueError(f"Débordement horizontal de {view['overflow']} px")
    if not view["anchor"]:
        raise ValueError(f"Ancre #{fragment} introuvable")
    if view["tabHidden"]:
        raise ValueError(f"L’onglet ciblé par #{fragment} est masqué")
    for url, width in view["images"]:
        if not width:
            raise ValueError(f"Image non décodée {url}")
        decoded.add(local_path(root, url))


def check_targets(page, root, pages, theme, decoded):
    entry = (root / "index.html").as_uri()
    targets = deque([f"{entry}?theme={theme}"])
    seen = set(targets)
    open_files = set()
    link_count = 0
    while targets:
        url = targets.popleft()
        show(page, url)
        target_file = local_path(root, url)
        if local_path(root, page.url) != target_file:
            raise ValueError(f"{url} ouvre une autre page {page.url}")
        open_files.add(target_file)
        check_view(page, root, theme, decoded, unquote(urlsplit(url).fragment))
        for href in page.locator(LINKS).evaluate_all("links => links.map(link => link.href)"):
            link_count += 1
            target = local_path(root, href)
            if not target.is_file():
                raise ValueError(f"Fichier lié introuvable {href}")
            if target.suffix == ".html":
                if parse_qs(urlsplit(href).query).get("theme") != [theme]:
                    raise ValueError(f"Thème perdu dans le lien {href}")
                if href not in seen:
                    seen.add(href)
                    targets.append(href)
    orphaned = set(pages) - open_files
    if orphaned:
        names = ", ".join(sorted(str(path.relative_to(root)) for path in orphaned))
        raise ValueError(f"Pages inaccessibles depuis index.html ({names})")
    return len(seen), link_count


def check_toggle(page, root, theme, decoded):
    entry = root / "index.html"
    show(page, f"{entry.as_uri()}?theme={theme}")
    other_theme = THEMES[theme]
    page.locator("button[data-theme-toggle]:visible").click()
    page.wait_for_function(
        "theme => document.documentElement.dataset.theme === theme", arg=other_theme
    )
    check_view(page, root, other_theme, decoded)
    for link in page.locator("a[href]:visible").all():
        href = link.evaluate("link => link.href")
        target = local_path(root, href)
        if target != entry and target.suffix == ".html":
            link.click()
            page.wait_for_url(href, wait_until="load")
            check_view(page, root, other_theme, decoded)
            return
    raise ValueError("Aucun lien visible vers une autre page depuis l’inventaire")


def visible(scope, role, name):
    control = scope.get_by_role(role, name=name, exact=True)
    expect(control).to_be_visible(timeout=5000)
    return control


def open_link(page, scope, label, destination, **state):
    def reached(url):
        parts = urlsplit(url)
        params = parse_qs(parts.query)
        return (parts.path.endswith(f"/{destination}")
                and all(params.get(key) == [value] for key, value in state.items()))

    visible(scope, "link", label).click()
    page.wait_for_url(reached)


def select_tab(page, label):
    bar = visible(page, "tablist", "Fiche appareil")
    tab = visible(bar, "tab", label)
    tab.click()
    expect(tab).to_have_attribute("aria-selected", "true")
    return visible(page, "tabpanel", label)


def reveal(scope, label):
    summary = scope.get_by_text(label, exact=True).and_(scope.locator("summary"))
    detail = summary.locator("..")
    if detail.get_attribute("open") is None:
        summary.click()
    expect(detail).to_have_attribute("open", "")
    return detail


def comparison_destination(href):
    parts = urlsplit(href)
    state = parse_qs(parts.query)
    state.pop("theme", None)
    return urlunsplit(("", "", Path(parts.path).name, urlencode(sorted(state.items()), doseq=True),
                       parts.fragment))


def check_comparison(page, main, theme):
    open_link(page, main, "Comparer la fiche avant / après", "comparaison.html")
    before = main.locator("[data-comparison-before]")
    after = main.locator("[data-comparison-after]")
    expect(before).to_have_count(len(COMPARISON_LINKS))
    expect(after).to_have_count(len(COMPARISON_LINKS))
    # Les cadres Avant documentent la console actuelle à partir des captures.
    suffix = "clair" if theme == "light" else "sombre"
    expected = {f"avant-{group}-{suffix}.webp": group for group in COMPARISON_LINKS}
    for before_frame, after_frame in zip(before.all(), after.all(), strict=True):
        capture = before_frame.get_by_role("img")
        expect(capture).to_be_visible()
        source = Path(capture.get_attribute("src")).name
        group = expected.pop(source, None)
        if group is None:
            raise ValueError(f"Capture Avant inattendue pour le thème {theme} ({source})")
        destinations = set()
        for link in after_frame.get_by_role("link").all():
            expect(link).to_be_visible()
            destinations.add(comparison_destination(link.evaluate("element => element.href")))
        missing = COMPARISON_LINKS[group] - destinations
        if missing:
            raise ValueError(f"Liens Après manquants pour {group} ({', '.join(sorted(missing))})")
    # Le test interactif se poursuit dans la vraie fiche ouverte depuis Après.
    open_link(page, after, "Ouvrir les commandes de l’appareil", "appareil.html", theme=theme)
    visible(page, "tabpanel", "Actions")


def check_overview(page):
    overview = select_tab(page, "Vue d’ensemble")
    notes = visible(overview, "region", "Notes")
    note = visible(notes, "textbox", "Notes")
    note.fill("Note fictive du contrôle navigateur")
    visible(notes, "button", "Enregistrer les notes").click()
    expect(note).to_have_value("Note fictive du contrôle navigateur")
    expect(notes.get_by_role("status")).to_contain_text("Notes enregistrées")
    correction = reveal(overview, "Corriger le suivi")
    state = visible(correction, "combobox", "État")
    state.select_option(label="Échec")
    expect(state.locator("option:checked")).to_have_text("Échec")
    expect(visible(correction, "button", "Corriger le suivi")).to_be_enabled()


def check_boot_settings(page):
    boot = select_tab(page, "Démarrage")
    protocol = visible(boot, "combobox", "Protocole")
    for label in ("HTTP", "TFTP"):
        protocol.select_option(label=label)
        expect(protocol.locator("option:checked")).to_have_text(label)
    local = visible(boot, "combobox", "Démarrage local")
    for label in ("Désactivé", "Activé manuellement"):
        local.select_option(label=label)
        expect(local.locator("option:checked")).to_have_text(label)
    expect(visible(boot, "button", "Enregistrer le démarrage")).to_be_enabled()


def check_device_commands(page):
    actions = select_tab(page, "Actions")
    commands = visible(actions, "region", "Commandes de l’appareil")
    dialog = page.get_by_role("dialog").and_(page.locator("#confirmation-commande"))
    for trigger, title in (
        ("Redémarrer", "Redémarrer l’appareil"),
        ("Arrêter", "Arrêter l’appareil"),
        ("Redémarrer pour refaire l’inventaire", "Redémarrer pour refaire l’inventaire"),
    ):
        visible(commands, "button", trigger).click()
        expect(dialog).to_have_accessible_name(title)
        expect(dialog).to_contain_text("atelier-01")
        expect(visible(dialog, "button", title)).to_be_enabled()
        visible(dialog, "button", "Annuler").click()
        expect(dialog).to_be_hidden()

    for title, feedback in (
        ("Redémarrer en mode récupération", "Mode récupération activé"),
        ("Quitter le mode récupération", "Mode récupération désactivé"),
    ):
        visible(commands, "button", title).click()
        expect(dialog).to_have_accessible_name(title)
        expect(dialog).to_contain_text("atelier-01")
        visible(dialog, "button", title).click()
        expect(dialog).to_be_hidden()
        expect(commands.get_by_role("status")).to_contain_text(feedback)
    visible(commands, "button", "Redémarrer en mode récupération")

    danger = visible(actions, "region", "Zone de danger")
    visible(danger, "link", "Effacer un disque")
    deletion = reveal(danger, "Supprimer cet appareil")
    confirmation = visible(deletion, "textbox", "Saisissez SUPPRIMER pour confirmer")
    expect(confirmation).to_have_attribute("pattern", "SUPPRIMER")
    visible(deletion, "button", "Supprimer l’appareil")


def check_diagnostic(page):
    storage = select_tab(page, "Stockage")
    reliability = visible(storage, "region", "Fiabilité et historique des disques")
    diagnosis = reveal(reliability, "Historique des diagnostics")
    expect(diagnosis.get_by_role("listitem").first).to_be_visible()
    open_link(page, reliability, "Programmer un diagnostic de disque", "diagnostic.html")
    visible(page, "combobox", "Test sur Atlas NVMe 512").select_option(label="Test SMART court")
    visible(page, "button", "Programmer les tests").click()
    page.wait_for_url(lambda url: urlsplit(url).fragment == "stockage"
                      and parse_qs(urlsplit(url).query).get("diagnostic") == ["actif"])
    storage = visible(page, "tabpanel", "Stockage")
    reliability = visible(storage, "region", "Fiabilité et historique des disques")
    visible(reliability, "button", "Annuler le diagnostic").click()
    expect(reliability.get_by_role("status")).to_contain_text("Diagnostic annulé")
    visible(reliability, "link", "Programmer un diagnostic de disque")


def check_ansible(page):
    panel = select_tab(page, "Ansible")
    automation = visible(panel, "region", "Automatisation Ansible")
    for label, feedback in (
        ("Synchroniser le dépôt", "Synchronisation du dépôt Ansible demandée"),
        ("Redéployer le rôle", "Redéploiement du rôle Ansible demandé"),
        ("Réessayer une exécution en échec", "Nouvelle exécution Ansible demandée"),
    ):
        visible(automation, "button", label).click()
        expect(automation.get_by_role("status")).to_contain_text(feedback)
    deployment = visible(panel, "region", "Redéploiement automatique")
    auto = visible(deployment, "checkbox", "Redéployer après les changements GitHub qui concernent cet appareil")
    auto.check()
    visible(deployment, "button", "Enregistrer le redéploiement automatique").click()
    expect(deployment.get_by_role("status")).to_contain_text("Redéploiement automatique activé")


def check_history(page):
    history = select_tab(page, "Historique")
    boot = visible(history, "region", "Démarrages réseau")
    menus = reveal(boot, "Historique des menus GRUB")
    table = menus.get_by_role("table")
    expect(table).to_be_visible()
    headers = table.get_by_role("columnheader")
    expect(headers.nth(2)).to_have_text("Par défaut")
    expect(headers.nth(3)).to_have_text("Entrée lancée")
    rows = table.locator("tbody").get_by_role("row")
    expect(rows).to_have_count(2)
    for row, selected in zip(rows.all(), ("Inventaire du matériel", "Démarrage local"), strict=True):
        cells = row.get_by_role("cell")
        expect(cells.nth(1)).to_have_text("Inventaire")
        expect(cells.nth(2)).to_have_text(selected)
    events = visible(history, "region", "Derniers événements")
    expect(events.get_by_role("listitem").first).to_be_visible()
    open_link(page, events, "Voir l’activité", "activite.html")
    expect(page.get_by_role("main").get_by_role("heading", level=1)).to_contain_text("Activité")


def check_conditional_device_controls(page, root, theme):
    comparison = f"{(root / 'comparaison.html').as_uri()}?theme={theme}"
    after = page.locator("[data-comparison-after]")
    show(page, comparison)
    open_link(page, after, "Voir une réservation DHCP existante", "appareil.html", reservation="active")
    boot = visible(page, "tabpanel", "Démarrage")
    reservation = visible(boot, "region", "Réservation DHCP")
    visible(reservation, "button", "Retirer la réservation").click()
    expect(reservation.get_by_role("status")).to_contain_text("Réservation DHCP retirée")

    show(page, comparison)
    open_link(page, after, "Voir le suivi après installation", "appareil.html", installation="atelier-01")
    overview = visible(page, "tabpanel", "Vue d’ensemble")
    followup = visible(overview, "region", "Suivi")
    open_link(page, followup, "Debian 13 · terminée", "suivi.html", phase="termine")
    page.go_back()
    boot = select_tab(page, "Démarrage")
    local = visible(boot, "combobox", "Démarrage local")
    expect(local.locator("option:checked")).to_have_text("Activé après installation PXE")

    show(page, comparison)
    open_link(page, after, "Voir une instruction d’arrêt en attente", "appareil.html", instruction="arret")
    overview = visible(page, "tabpanel", "Vue d’ensemble")
    followup = visible(overview, "region", "Suivi")
    visible(followup, "button", "Annuler l’instruction").click()
    expect(followup.get_by_role("status")).to_contain_text("Instruction annulée")

    show(page, comparison)
    open_link(page, after, "Voir une installation programmée", "appareil.html", installation="programmee")
    overview = visible(page, "tabpanel", "Vue d’ensemble")
    followup = visible(overview, "region", "Suivi")
    open_link(page, followup, "Voir le suivi", "suivi.html", phase="attente")
    page.go_back()
    visible(followup, "button", "Annuler l’installation programmée").click()
    expect(followup.get_by_role("status")).to_contain_text("Installation programmée annulée")

    show(page, comparison)
    open_link(page, after, "Voir le résultat d’un diagnostic", "appareil.html", diagnostic="termine")
    storage = visible(page, "tabpanel", "Stockage")
    results = storage.get_by_role("listitem").filter(has_text="Test SMART court · Atlas NVMe 512")
    expect(results).to_be_visible()

    show(page, comparison)
    open_link(page, after, "Voir le module désactivé", "appareil.html", ansible="desactive")
    ansible = visible(page, "tabpanel", "Ansible")
    expect(ansible.get_by_role("button", name="Synchroniser le dépôt", exact=True)).to_have_count(0)
    open_link(page, ansible, "Voir l’exemple avec le module activé", "appareil.html")
    visible(ansible, "button", "Synchroniser le dépôt")


def check_device_detail(page, root, theme):
    show(page, f"{(root / 'index.html').as_uri()}?theme={theme}")
    open_link(page, page.get_by_role("main"), "atelier-01", "appareil.html")
    main = page.get_by_role("main")
    visible(main, "heading", "atelier-01")
    visible(main, "link", "Programmer une installation")
    visible(main, "link", "Activité")
    check_comparison(page, main, theme)
    check_overview(page)
    material = select_tab(page, "Matériel")
    inventory = reveal(material, "Inventaire JSON brut")
    expect(inventory.locator("pre")).to_be_visible()
    json.loads(inventory.locator("pre").inner_text())
    check_boot_settings(page)
    check_ansible(page)
    check_device_commands(page)
    check_diagnostic(page)
    check_history(page)
    check_conditional_device_controls(page, root, theme)


def check_variant(browser, root, pages, width, height, theme, decoded):
    context = browser.new_context(
        viewport={"width": width, "height": height},
        color_scheme=theme,
        offline=True,
        reduced_motion="reduce",
        service_workers="block",
    )
    errors = []
    context.route("**/*", lambda route: restrict_request(root, route, errors))
    context.on("requestfailed", lambda request: errors.append(f"{request.url} {request.failure}"))
    page = context.new_page()
    page.set_default_timeout(5000)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("console", lambda log: errors.append(log.text) if log.type == "error" else None)
    try:
        show(page, (root / "index.html").as_uri())
        check_view(page, root, theme, decoded, automatic=True)
        destinations, links = check_targets(page, root, pages, theme, decoded)
        check_toggle(page, root, theme, decoded)
        check_device_detail(page, root, theme)
        if errors:
            raise ValueError("Erreurs du navigateur")
    except (Error, AssertionError, ValueError) as error:
        details = "\n".join(dict.fromkeys(errors))
        location = f"{width} × {height}, {theme}, {page.url}"
        raise SystemExit(f"{location}\n{error}\n{details}".rstrip()) from error
    finally:
        context.close()
    print(f"{width} × {height}, {theme} — {links} occurrences, {destinations} destinations")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT, help="répertoire de la maquette")
    args = parser.parse_args()
    root = args.root.resolve()
    if not (root / "index.html").is_file():
        parser.error(f"index.html introuvable dans {root}")
    pages = sorted(root.rglob("*.html"))
    decoded = set()
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="chromium")
        for width, height in VIEWPORTS:
            for theme in THEMES:
                check_variant(browser, root, pages, width, height, theme, decoded)
        browser.close()
    unused = {path.resolve() for path in root.rglob("*.webp")} - decoded
    if unused:
        raise SystemExit("Aucun rendu pour " + ", ".join(sorted(path.name for path in unused)))
    print(f"Rendu file:// vérifié — {len(pages)} pages HTML, {len(decoded)} images")
    print("Avant — six captures de la console par thème reliées à leurs fichiers")
    print("Après — liens des six cadres et fonctions de la fiche proposée vérifiés dans leurs panneaux")


if __name__ == "__main__":
    main()
