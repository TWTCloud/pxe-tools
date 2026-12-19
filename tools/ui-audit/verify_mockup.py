#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Vérifie les liens et le rendu de la maquette ouverte en file:// avec Chromium."""

import argparse
from collections import deque
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit
from urllib.request import url2pathname

from playwright.sync_api import Error, sync_playwright


ROOT = Path(__file__).resolve().parents[2] / "docs/maquettes/console-2026-12"
VIEWPORTS = ((1440, 900), (390, 844))
THEMES = {"light": "dark", "dark": "light"}
LINKS = "a[href], area[href]"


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
            tabHidden: anchor?.getAttribute('role') === 'tabpanel' && !anchor.checkVisibility(),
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
        if errors:
            raise ValueError("Erreurs du navigateur")
    except (Error, ValueError) as error:
        details = "\n".join(dict.fromkeys(errors))
        location = f"{width} × {height}, {theme}, {page.url}"
        raise SystemExit(f"{location}\n{error}\n{details}".rstrip()) from error
    finally:
        context.close()
    print(f"{width} × {height}, {theme} — {links} occurrences de lien, {destinations} destinations")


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


if __name__ == "__main__":
    main()
