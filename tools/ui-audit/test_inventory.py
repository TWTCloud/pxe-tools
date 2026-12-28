#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the Inventory UI with the disposable audit server and real Chromium."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import re
import sqlite3
from tempfile import TemporaryDirectory
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import expect, sync_playwright

from capture import FIXED_TIME, IMAGE_CATALOG, REPO, Series, THEMES, VIEWPORTS, catalog_shot, console, setup


INVENTORY = "/admin/inventaire"
ZONE = "Pacific/Pago_Pago"
OBSERVED = "2026-12-19T10:37:12Z"
NEXT_OBSERVED = "2026-12-19T11:10:00Z"


def add_page_two(database):
    """Add only invented identities, with a known first and last sort position."""
    with closing(sqlite3.connect(database)) as db, db:
        for device_id in range(100, 118):
            name = (
                "aaa-audit-premier" if device_id == 100 else
                "zzzz-identifiant-tres-long-sans-coupure-dernier-117" if device_id == 117 else
                f"poste-audit-{device_id}"
            )
            changed = "2026-12-19 12:01:00" if device_id == 117 else "2026-12-19 09:00:00"
            db.execute(
                """INSERT INTO machines(id, mac, hostname, status, inventory_json,
                                        last_seen_at, created_at, updated_at)
                   VALUES(?, ?, ?, 'discovered', ?, ?, ?, ?)""",
                (
                    device_id,
                    f"02:00:00:10:00:{device_id - 100:02x}",
                    name,
                    json.dumps({"discovery_ip": f"198.51.100.{device_id}"}),
                    "2026-12-19 09:00:00",
                    "2026-12-19 08:00:00",
                    changed,
                ),
            )


def restricted_route(origin):
    def handle(route):
        if route.request.url.startswith(origin + "/"):
            route.continue_()
        else:
            route.abort()
    return handle


def context(browser, origin, state, width, theme, *, javascript=True, fixed=False):
    browser_context = browser.new_context(
        viewport={"width": width, "height": VIEWPORTS[width]},
        device_scale_factor=1,
        locale="fr-FR",
        color_scheme=theme,
        reduced_motion="reduce",
        timezone_id=ZONE,
        has_touch=width == 390,
        storage_state=state,
        java_script_enabled=javascript,
        ignore_https_errors=True,
        service_workers="block",
    )
    browser_context.route("**/*", restricted_route(origin))
    page = browser_context.new_page()
    page.set_default_timeout(10000)
    if fixed:
        page.clock.set_fixed_time(FIXED_TIME)
    return browser_context, page


def visit(page, origin, path=INVENTORY):
    response = page.goto(origin + path, wait_until="load")
    assert response.status == 200, (path, response.status)


def table(page):
    region = page.get_by_role("region", name="Inventaire des appareils")
    expect(region).to_have_count(1)
    expect(region.get_by_role("table")).to_have_count(1)
    for heading in ("Identité", "IP observée", "État et opération", "Dernière observation"):
        expect(region.get_by_role("columnheader", name=re.compile(heading))).to_have_count(1)
    return region


def row_for(page, name):
    return table(page).get_by_role("row").filter(
        has=page.get_by_role("link", name=name, exact=True)
    )


def filtered(page, *, name="", status="", sort="name", per_page="25"):
    form = page.get_by_role("form", name="Filtrer l’inventaire")
    form.get_by_role("searchbox", name="Recherche").fill(name)
    form.get_by_role("combobox", name="État").select_option(status)
    form.get_by_role("combobox", name="Trier par").select_option(sort)
    form.get_by_role("combobox", name="Par page").select_option(per_page)
    form.get_by_role("button", name="Filtrer").click()
    expect(page).to_have_url(re.compile(r"/admin/inventaire\?"))


def check_empty(page, origin):
    visit(page, origin)
    expect(page.get_by_role("heading", name="Inventaire", exact=True)).to_have_count(1)
    expect(page.get_by_text("Aucun appareil dans l’inventaire", exact=False)).to_be_visible()
    expect(page.get_by_text("Les appareils détectés par PXE apparaîtront ici.", exact=True)).to_be_visible()
    expect(page.get_by_role("region", name="Inventaire des appareils")).to_have_count(0)
    filtered(page, name="aucune-machine-audit")
    expect(page.get_by_text("Aucun appareil ne correspond aux filtres", exact=False)).to_be_visible()
    page.get_by_role("link", name="Voir tout l’inventaire").click()
    expect(page).to_have_url(re.compile(r"/admin/inventaire$"))


def check_scrolling_and_focus(page, width):
    region = table(page)
    assert page.evaluate(
        "document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
    ), "la page déborde horizontalement"
    page.get_by_role("combobox", name="Par page").focus()
    for _ in range(30):
        page.keyboard.press("Tab")
        if region.evaluate("node => node === document.activeElement"):
            break
    else:
        raise AssertionError("la région du tableau n’est pas accessible au clavier")
    assert region.evaluate("node => node.matches(':focus-visible')"), "focus invisible"
    assert region.evaluate("node => getComputedStyle(node).outlineStyle") != "none"
    if width == 390:
        assert region.evaluate("node => node.scrollWidth > node.clientWidth"), "table non défilante"
        page.keyboard.press("ArrowRight")
        page.wait_for_function(
            """() => document.querySelector('[aria-label="Inventaire des appareils"]').scrollLeft > 0"""
        )
    for identifier in row_for(page, "atelier-01").locator(".component-identifier").all():
        check_identifier_on_one_line(identifier)


def check_identifier_on_one_line(identifier):
    lines = identifier.evaluate("""node => {
        const range = document.createRange();
        range.selectNodeContents(node);
        return range.getClientRects().length;
    }""")
    assert lines == 1, "un identifiant est coupé sur plusieurs lignes"


def check_clock(page):
    observed = row_for(page, "atelier-01").locator("time")
    expect(observed).to_have_attribute("datetime", OBSERVED)
    expect(observed).to_contain_text("18 déc.")
    expect(observed).to_contain_text("23:37:12")
    expect(observed).to_contain_text(re.compile(r"(?:UTC|GMT)[−-]11\s*$"))
    expect(row_for(page, "02:00:00:00:00:0d").get_by_text("Jamais observé")).to_be_visible()


def check_filters_and_paging(page, origin):
    visit(page, origin)
    expect(page.get_by_role("link", name="Ajouter un appareil", exact=True)).to_have_count(1)
    expect(table(page).locator("tbody tr")).to_have_count(25)
    expect(page.get_by_role("navigation", name="Pagination")).to_contain_text("Page 1 sur 2")
    for value in ("atelier-01", "02:00:00:00:00:01", "192.0.2.21"):
        visit(page, origin)
        filtered(page, name=value)
        expect(row_for(page, "atelier-01")).to_have_count(1)
        expect(table(page).locator("tbody tr")).to_have_count(1)
    visit(page, origin)
    filtered(page, status="failed")
    expect(row_for(page, "atelier-08")).to_have_count(1)
    expect(table(page).locator("tbody tr")).to_have_count(1)
    visit(page, origin)
    page.get_by_role("navigation", name="Synthèse de l’inventaire").get_by_role(
        "link", name=re.compile("Échecs")
    ).click()
    expect(row_for(page, "atelier-08")).to_have_count(1)
    expect(table(page).locator("tbody tr")).to_have_count(1)
    visit(page, origin)
    filtered(page, per_page="50")
    expect(table(page).locator("tbody tr")).to_have_count(31)
    expect(page.get_by_role("navigation", name="Pagination")).to_contain_text("Page 1 sur 1")
    visit(page, origin)
    filtered(page, sort="recent")
    long_name = table(page).locator("tbody tr").first.get_by_role("link", name=re.compile("zzzz-"))
    expect(long_name).to_be_visible()
    check_identifier_on_one_line(long_name)
    assert page.evaluate(
        "document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
    ), "l’identifiant long fait déborder la page"
    visit(page, origin)
    filtered(page, sort="status")
    expect(table(page).locator("tbody tr").first.get_by_role("link", name="atelier-04")).to_be_visible()
    visit(page, origin)
    filtered(page, sort="name")
    ordered_names = table(page).locator('tbody th[scope="row"] a').all_text_contents()
    assert ordered_names.index("aaa-audit-premier") < ordered_names.index("atelier-01")
    page.get_by_role("navigation", name="Pagination").get_by_role("link", name="Suivante").click()
    expect(page.get_by_role("navigation", name="Pagination")).to_contain_text("Page 2 sur 2")
    expect(row_for(page, "zzzz-identifiant-tres-long-sans-coupure-dernier-117")).to_have_count(1)
    page.get_by_role("navigation", name="Pagination").get_by_role("link", name="Précédente").click()
    expect(page.get_by_role("navigation", name="Pagination")).to_contain_text("Page 1 sur 2")


def check_bulk(page, origin):
    for label, destination, title in (
        ("Déployer", f"{INVENTORY}/bulk", "Déploiement Debian par lots"),
        ("Supprimer", f"{INVENTORY}/bulk-delete", "Suppression par lots"),
    ):
        visit(page, origin)
        form = page.locator("[data-fleet-selection]")
        select_all = form.get_by_role("checkbox", name="Sélectionner cette page")
        expect(select_all).to_be_visible()
        button = form.get_by_role("button", name=label)
        expect(button).to_be_disabled()
        first = form.get_by_role("checkbox", name="Sélectionner atelier-01")
        second = form.get_by_role("checkbox", name="Sélectionner atelier-02")
        first.check()
        expect(button).to_be_enabled()
        assert select_all.evaluate("node => node.indeterminate"), "sélection partielle non annoncée"
        second.check()
        expect(form.locator("[data-fleet-count]")).to_contain_text("2 sélectionnés")
        button.click()
        actual = urlsplit(page.url)
        assert actual.path == destination, actual.path
        assert parse_qs(actual.query).get("machine_ids[]") == ["1", "2"], actual.query
        expect(page.get_by_role("heading", name=title)).to_be_visible()
        assert page.locator('fieldset input[name="machine_ids[]"]:checked').evaluate_all(
            "nodes => nodes.map(node => node.value)"
        ) == ["1", "2"]


def check_refresh(page, origin, database, width):
    visit(page, origin)
    form = page.locator("[data-fleet-selection]")
    form.get_by_role("checkbox", name="Sélectionner atelier-01").check()
    page.evaluate("document.activeElement.blur()")
    if width == 390:
        region = table(page)
        region.evaluate("node => { node.scrollLeft = 120; }")
        assert region.evaluate("node => node.scrollLeft") == 120
    with closing(sqlite3.connect(database)) as db, db:
        db.execute("UPDATE machines SET last_seen_at='2026-12-19 11:10:00' WHERE id=1")
    expect(row_for(page, "atelier-01").locator("time")).to_have_attribute("datetime", NEXT_OBSERVED, timeout=15000)
    expect(row_for(page, "atelier-01").locator("time")).to_contain_text("00:10:00")
    expect(form.get_by_role("checkbox", name="Sélectionner atelier-01")).to_be_checked()
    if width == 390:
        assert table(page).evaluate("node => node.scrollLeft") == 120, "le défilement du tableau se perd après actualisation"


def check_capture_stability(browser, origin, state, fixed_time):
    """The catalogue tab bar is captured at the same place, whatever happened while the page settled."""
    with TemporaryDirectory() as temp:
        series = Series(browser, Path(temp), origin, 390, "dark", {}, fixed_time=fixed_time)
        try:
            series.context.add_cookies(state["cookies"])
            catalog_shot(series, "windows", "settled")
            bar = series.page.locator(".catalog-tab-list")
            settled_offset = bar.evaluate("node => node.scrollLeft")
            # The console moves the bar only when the selected tab leaves it: a layout still settling
            # can leave that tab at the other edge for good, as one CI capture showed.
            series.page.locator("#catalog-tab-windows").evaluate(
                "tab => tab.scrollIntoView({block: 'nearest', inline: 'start', behavior: 'instant'})")
            assert bar.evaluate("node => node.scrollLeft") != settled_offset, "la barre n’a pas bougé"
            series.shot("shifted")
            settled, shifted = (Path(temp, f"{name}-390-sombre.png").read_bytes()
                                for name in ("settled", "shifted"))
            assert settled == shifted, "la capture du catalogue dépend de la position prise au chargement"
        finally:
            series.context.close()


def run_empty(browser, binary, clock_library, fixture_repo, widths, themes):
    with console(binary, empty=True, clock_library=clock_library, fixture_repo=fixture_repo) as (origin, _):
        initializer = Series(browser, None, origin, 1440, "light", {}, fixed_time=FIXED_TIME if clock_library else None)
        try:
            setup(initializer, capture=False)
            state = initializer.context.storage_state()
            for width in widths:
                for theme in themes:
                    browser_context, page = context(browser, origin, state, width, theme, fixed=bool(clock_library))
                    try:
                        check_empty(page, origin)
                    finally:
                        browser_context.close()
        finally:
            initializer.context.close()


def run_populated(browser, binary, clock_library, fixture_repo, widths, themes):
    with console(binary, empty=False, clock_library=clock_library, fixture_repo=fixture_repo) as (origin, database):
        initializer = Series(browser, None, origin, 1440, "light", {}, fixed_time=FIXED_TIME if clock_library else None)
        try:
            setup(initializer, capture=False)
            state = initializer.context.storage_state()
            check_capture_stability(browser, origin, state, FIXED_TIME if clock_library else None)
            add_page_two(database)
            for width in widths:
                for theme in themes:
                    browser_context, page = context(browser, origin, state, width, theme, fixed=bool(clock_library))
                    try:
                        visit(page, origin)
                        check_scrolling_and_focus(page, width)
                        check_clock(page)
                        if theme == themes[0]:
                            check_filters_and_paging(page, origin)
                            check_bulk(page, origin)
                    finally:
                        browser_context.close()
            refresh_width = 390 if 390 in widths else widths[0]
            browser_context, page = context(browser, origin, state, refresh_width, themes[0], fixed=bool(clock_library))
            try:
                check_refresh(page, origin, database, refresh_width)
            finally:
                browser_context.close()
            browser_context, page = context(
                browser, origin, state, widths[0], themes[0], javascript=False
            )
            try:
                visit(page, origin)
                observed = row_for(page, "atelier-01").locator("time")
                expect(observed).to_have_attribute("datetime", NEXT_OBSERVED)
                expect(observed).to_have_text("2026-12-19 11:10:00 UTC")
            finally:
                browser_context.close()
        finally:
            initializer.context.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--clock-library", type=Path)
    parser.add_argument("--fixture-repo", type=Path, default=REPO)
    parser.add_argument("--width", type=int, choices=VIEWPORTS, action="append")
    parser.add_argument("--theme", choices=THEMES, action="append")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    clock_library = args.clock_library.resolve(strict=True) if args.clock_library else None
    fixture_repo = args.fixture_repo.resolve(strict=True)
    widths = args.width or list(VIEWPORTS)
    themes = args.theme or list(THEMES)
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="chromium")
        try:
            run_empty(browser, binary, clock_library, fixture_repo, widths, themes)
            run_populated(browser, binary, clock_library, fixture_repo, widths, themes)
        finally:
            browser.close()
    print(f"Inventaire navigateur : {len(widths)} tailles × {len(themes)} thèmes, interactions et repli UTC OK")


if __name__ == "__main__":
    main()
