#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Select and copy the confirmation words of the real console in Chromium, Firefox and WebKit."""

import argparse
from pathlib import Path

from playwright.sync_api import TimeoutError as PlaywrightTimeout, sync_playwright

from capture import REPO, Series, console, setup


DEVICE = "/admin/inventaire/1"
# Page, selector of the field, what reveals it, and the word that it asks for.
FIELDS = (
    (DEVICE, "#delete-confirm", 'details:has(#delete-confirm) > summary', "SUPPRIMER"),
    (DEVICE + "/wipe-disks", "#wipe-confirm", None, "EFFACER"),
    ("/settings", "#reset-devices", 'a[href="#reset-inventory-dialog"]', "REINITIALISER"),
)
# Over HTTP on the local network, browsers do not provide navigator.clipboard.
HTTP = "Object.defineProperty(Navigator.prototype, 'clipboard', {get: () => undefined});"
REFUSED = HTTP + "Document.prototype.execCommand = () => false;"
# Longer than the wait of a click that a second one may follow.
SETTLED = 700


# A button that copies some time after a click, without any code of the console.
WITNESS = """<textarea>mot</textarea><button onclick="const start = performance.now(); setTimeout(() => {
document.querySelector('textarea').select(); const copied = document.execCommand('copy');
document.title = copied + ' après ' + Math.round(performance.now() - start) + ' ms'; }, DELAY)">Copier</button>"""
TRACE = """for (const type of ['pointerdown', 'click', 'dblclick']) addEventListener(type, event => {
(window.copyTrace ??= []).push(`${type}${event.detail} ${Math.round(performance.now())}`); }, true);
const exec = Document.prototype.execCommand; Document.prototype.execCommand = function (...args) {
const result = exec.apply(this, args); (window.copyTrace ??= []).push(`copie ${result} ${Math.round(performance.now())}`);
return result; };"""


def witness(browser, delay):
    page = browser.new_page()
    try:
        page.set_content(WITNESS.replace("DELAY", str(delay)))
        page.locator("button").click()
        page.wait_for_function("document.title !== ''")
        return f"{delay} ms : {page.title()}, {page.evaluate('document.visibilityState')}"
    finally:
        page.close()


def selection(page):
    return page.evaluate("getSelection().toString()")


def exercise(page, field, word, refused):
    """Return what each gesture did, beside what it should have done."""
    form = page.locator("form").filter(has=field)
    button = form.locator("[data-copy-word]")
    status = form.locator(".copy-word-status")
    results = []

    def point(offset):
        # Pasting into the field may have scrolled the page.
        button.scroll_into_view_if_needed()
        box = button.bounding_box()
        return box["x"] + offset, box["y"] + box["height"] / 2

    def reset():
        page.evaluate("getSelection().removeAllRanges()")
        field.evaluate("node => { node.value = ''; }")
        status.evaluate("node => { node.textContent = ''; }")

    def copied():
        try:
            page.wait_for_function("node => node.textContent === 'Copié'", arg=status.element_handle(), timeout=2000)
        except PlaywrightTimeout:
            return f"aucun « Copié », sélection {selection(page)!r}, {page.evaluate('window.copyTrace.slice(-4)')}"
        if not field.evaluate("node => node === document.activeElement && node.value === ''"):
            return "le champ vide n’a pas repris le focus"
        page.keyboard.press("ControlOrMeta+v")
        return field.input_value()

    def selected():
        page.wait_for_timeout(SETTLED)
        return selection(page) + status.inner_text()

    for name, clicks in (("double-clic", 2), ("triple-clic", 3)):
        reset()
        page.mouse.click(*point(25), click_count=clicks, delay=20)
        results.append((name, selected(), word))

    reset()
    page.mouse.move(*point(10))
    page.mouse.down()
    page.mouse.move(*point(45), steps=6)
    page.mouse.up()
    observed = selected()
    # Browsers extend a drag to the whole word or not. Either way it stays inside the word.
    results.append(("glissé", observed, observed if observed and observed in word else "une partie du mot"))

    for name, gesture in (
        ("Entrée", lambda: button.press("Enter")),
        ("Espace", lambda: button.press("Space")),
        ("clic", lambda: page.mouse.click(*point(25))),
    ):
        reset()
        gesture()
        results.append((name, selected() if refused else copied(), word))
    return results


def check(browser, origin, state, mode, script):
    context = browser.new_context(
        viewport={"width": 1440, "height": 1000}, locale="fr-FR", reduced_motion="reduce",
        storage_state=state, ignore_https_errors=True, service_workers="block",
    )
    failures = []
    try:
        page = context.new_page()
        page.set_default_timeout(10000)
        page.add_init_script(TRACE)
        if script:
            page.add_init_script(script)
        for path, selector, opener, word in FIELDS:
            assert page.goto(origin + path, wait_until="load").status == 200, path
            if opener:
                page.locator(opener).click()
            opened = page.url
            for gesture, observed, expected in exercise(page, page.locator(selector), word, script == REFUSED):
                if observed != expected:
                    failures.append(f"{browser.browser_type.name}, {mode}, {word}, {gesture} : "
                                    f"{observed!r} au lieu de {expected!r}")
            assert page.url == opened, "un geste a envoyé le formulaire"
    finally:
        context.close()
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--fixture-repo", type=Path, default=REPO)
    args = parser.parse_args()
    failures = []
    with (sync_playwright() as playwright,
          console(args.binary.resolve(strict=True), empty=False,
                  fixture_repo=args.fixture_repo.resolve(strict=True)) as (origin, _)):
        state = None
        for engine in (playwright.chromium, playwright.firefox, playwright.webkit):
            browser = engine.launch()
            try:
                if state is None:
                    initializer = Series(browser, None, origin, 1440, "light", {})
                    setup(initializer, capture=False)
                    state = initializer.context.storage_state()
                    initializer.context.close()
                print(engine.name, *(witness(browser, delay) for delay in (0, 200, 400, 700)), sep="\n  ")
                for mode, script in (("HTTPS", None), ("HTTP", HTTP), ("copie refusée", REFUSED)):
                    failures += check(browser, origin, state, mode, script)
            finally:
                browser.close()
    if failures:
        raise SystemExit("\n".join(failures))
    print(f"Mot de confirmation : {len(FIELDS)} champs × 3 navigateurs × 3 modes de copie OK")


if __name__ == "__main__":
    main()
