// SPDX-License-Identifier: LGPL-3.0-only
/** Les contrôles communs à tous les écrans. */
import { expect, type Locator, type Page } from "@playwright/test";

/** Ouvre un écran et attend ses données : son titre, puis plus aucun indicateur de chargement. */
export async function ouvrir(page: Page, chemin: string, titre: string | RegExp) {
  await page.goto(`/app/#${chemin}`);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(titre);
  await expect(page.getByLabel(/^Chargement/)).toHaveCount(0);
}

/** Ouvre un écran d’avant la session : son adresse est celle du serveur, son sujet est le titre de la carte. */
export async function ouvrirEntree(page: Page, chemin: string, titre: string | RegExp) {
  await page.goto(chemin);
  await expect(page.getByRole("heading", { level: 2 })).toHaveText(titre);
}

/**
 * Ce qui dépasse à droite de l’écran. `main` coupe ce qui déborde : la largeur de la page ne suffit pas, il faut
 * mesurer chaque élément. Une zone faite pour défiler (onglets, tableau, journal) a le droit d’être plus large.
 */
function debordements(): string[] {
  const largeur = document.documentElement.clientWidth;
  const trop = document.documentElement.scrollWidth > largeur ? [`la page mesure ${document.documentElement.scrollWidth} px`] : [];
  const defile = (e: Element) => {
    for (let p = e.parentElement; p && p.id !== "contenu"; p = p.parentElement)
      if (/auto|scroll/.test(getComputedStyle(p).overflowX) && p.scrollWidth > p.clientWidth && p.getBoundingClientRect().right <= largeur + 1) return true;
    return false;
  };
  for (const e of document.querySelectorAll("body *")) {
    if (e.closest("[aria-hidden=true], .sr-only, svg *")) continue;
    const { width, height, right } = e.getBoundingClientRect();
    if (width === 0 || height === 0 || right <= largeur + 1) continue;
    if (!e.checkVisibility({ opacityProperty: true, visibilityProperty: true }) || defile(e)) continue;
    trop.push(`${e.tagName.toLowerCase()} « ${(e.textContent ?? "").trim().slice(0, 40)} » finit à ${Math.round(right)} px sur ${largeur}`);
  }
  return trop;
}

export async function sansDebordement(page: Page) {
  // La mise en page suit la largeur au rendu suivant.
  await expect.poll(() => page.evaluate(debordements), { message: "rien ne dépasse à droite" }).toEqual([]);
}

const THEMES = { clair: "light", sombre: "dark" } as const;

/** Un écran s’ouvre aux deux largeurs de téléphone, en clair et en sombre, sans rien couper. */
export async function verifierOuverture(page: Page, chemin: string, titre: string | RegExp, ouvre = ouvrir) {
  for (const [theme, valeur] of Object.entries(THEMES)) {
    await page.emulateMedia({ colorScheme: valeur });
    await page.setViewportSize({ width: 320, height: 720 });
    // Une ancre seule ne recharge pas la page : chaque thème part d’une page neuve.
    await page.goto("about:blank");
    await ouvre(page, chemin, titre);
    await expect(page.locator("html"), theme).toHaveAttribute("data-mode", valeur);
    await sansDebordement(page);
    await page.setViewportSize({ width: 390, height: 844 });
    await sansDebordement(page);
  }
}

/** Le nom de l’élément qui a le focus, et ce que son apparence doit au focus. */
async function lireFocus(): Promise<{ nom: string; visible: boolean }> {
  const e = document.activeElement;
  if (!(e instanceof HTMLElement) || e === document.body) return { nom: "", visible: false };
  const attendre = () => new Promise((rendre) => setTimeout(rendre, 40));
  const apparence = () => {
    // Une transition ne part qu’au rendu suivant : sur une machine chargée, on lirait encore l’apparence d’avant.
    for (const animation of document.getAnimations()) if (animation instanceof CSSTransition) animation.finish();
    const lu: string[] = [];
    // Un champ montre souvent son contour sur le cadre qui l’entoure.
    for (let n: Element | null = e, rang = 0; n && rang < 3; n = n.parentElement, rang += 1)
      for (const partie of [null, "::before", "::after"]) {
        const s = getComputedStyle(n, partie);
        lu.push(s.outlineStyle === "none" ? "" : `${s.outlineWidth} ${s.outlineColor}`, s.boxShadow, s.borderColor, s.backgroundColor);
      }
    return lu.join("|");
  };
  await attendre();
  const avec = apparence();
  // Le focus s’absente le temps de comparer, sans que la page le sache : un sous-menu ouvert par lui se refermerait.
  const taire = (evenement: Event) => evenement.stopImmediatePropagation();
  const annonces = ["blur", "focusout", "focus", "focusin"];
  for (const nom of annonces) window.addEventListener(nom, taire, true);
  e.blur();
  await attendre();
  const sans = apparence();
  e.focus({ preventScroll: true, focusVisible: true } as FocusOptions);
  for (const nom of annonces) window.removeEventListener(nom, taire, true);
  const nom = e.getAttribute("aria-label") ?? (e.textContent?.trim() || e.getAttribute("placeholder") || e.tagName.toLowerCase());
  return { nom, visible: avec !== sans };
}

/** Avance à la touche Tab et vérifie l’ordre annoncé ; chaque arrêt doit se voir. */
export async function parcourirAuClavier(page: Page, ordre: (string | RegExp)[]) {
  for (const attendu of ordre) {
    await page.keyboard.press("Tab");
    const { nom, visible } = await page.evaluate(lireFocus);
    if (typeof attendu === "string") expect(nom).toBe(attendu);
    else expect(nom).toMatch(attendu);
    expect(visible, `le focus se voit sur « ${nom} »`).toBe(true);
  }
}

/** Ouvre au clavier un menu ou une fenêtre, le ferme avec Échap, et vérifie que le focus revient d’où il vient. */
export async function ouvreEtFermeAuClavier(page: Page, declencheur: Locator, contenu: Locator) {
  await declencheur.focus();
  await page.keyboard.press("Enter");
  await expect(contenu).toBeVisible();
  await expect.poll(() => contenu.evaluate((c) => c.contains(document.activeElement)), { message: "le focus entre dans ce qui s’ouvre" }).toBe(true);
  await page.keyboard.press("Escape");
  await expect(contenu).toBeHidden();
  await expect(declencheur).toBeFocused();
}

/** Le vrai champ d’un secret : sans le focus, Kumo le recouvre d’un masque qui porte le même nom. */
export const champSecret = (dans: Page | Locator, libelle: string) => dans.getByLabel(libelle, { exact: true }).and(dans.locator("input"));

/** Saisit un secret. Déjà rempli, le champ est en lecture seule sous son masque : il faut d’abord l’ouvrir. */
export async function saisirSecret(dans: Page | Locator, libelle: string, valeur: string) {
  const champ = champSecret(dans, libelle);
  if (!(await champ.isEditable())) await dans.getByRole("button", { name: new RegExp(`^${libelle}, `) }).click();
  await champ.fill(valeur);
}
