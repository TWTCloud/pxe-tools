// SPDX-License-Identifier: LGPL-3.0-only
/** Les réglages du serveur : réseau, mises à jour, accès, découverte, menu de démarrage, zone de danger. */
import { createServer, type AddressInfo } from "node:net";
import { expect, test, type Page } from "./outils/essai.ts";
import { ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";
import { LECTURE_TROP_TOT, dossierInstalle } from "./outils/reglages.ts";
import { jouer, modifierReponse } from "./outils/reponses.ts";

const TITRE = "Réglages";
const section = (page: Page, id: string) => page.locator(`#s-${id}`);

test.beforeEach(({ surveillance }) => surveillance.tolerer(LECTURE_TROP_TOT));

test("rien n’est demandé avant de connaître les droits du compte", async ({ page }) => {
  test.fail(true, "Défaut de la PR 414 : ouverte directement, la page lit toutes les sections avant de savoir lesquelles sont permises.");
  const demandes: string[] = [];
  page.on("request", (r) => demandes.push(new URL(r.url()).pathname));
  await ouvrir(page, "/reglages", TITRE);
  expect(demandes).not.toContain("/settings/updates/status");
});

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await dossierInstalle(page);
  await verifierOuverture(page, "/reglages", TITRE);
});

test("un lien direct arrive sur sa section", async ({ page }) => {
  test.fail(true, "Défaut de la PR 414 : la page défile avant l’arrivée des données, qui repoussent ensuite la section hors de l’écran.");
  await page.setViewportSize({ width: 390, height: 844 });
  await ouvrir(page, "/reglages/decouverte", TITRE);
  await expect(section(page, "decouverte")).toBeInViewport();
});

for (const [ou, largeur] of [["la liste, sur un téléphone", 390], ["le sommaire, sur un grand écran", 1440]] as const)
  test(`une section s’atteint par ${ou}`, async ({ page }) => {
    test.fail(true, "Défaut de la PR 414 : le défilement animé et celui du changement d’adresse s’annulent, la page ne bouge pas.");
    await page.setViewportSize({ width: largeur, height: 844 });
    await ouvrir(page, "/reglages", TITRE);
    if (largeur === 390) {
      await page.getByRole("combobox", { name: "Aller à une section" }).click();
      await page.getByRole("option", { name: "Zone de danger" }).click();
    } else await page.getByRole("navigation", { name: "Sommaire des réglages" }).getByRole("link", { name: "Zone de danger" }).click();
    await expect(page).toHaveURL(/#\/reglages\/danger$/);
    await expect(section(page, "danger")).toBeInViewport();
  });

test("changer le démarrage par le réseau demande une confirmation, et rien ne part avant", async ({ page }) => {
  // Le vrai serveur redémarrerait pour l’appliquer.
  const demandes = await jouer(page, "PUT", "/admin/api/settings/network", { jobs: [] });
  await page.setViewportSize({ width: 320, height: 720 });
  await dossierInstalle(page);
  await ouvrir(page, "/reglages/demarrage-reseau", TITRE);
  const reseau = section(page, "demarrage-reseau");
  const appliquer = reseau.getByRole("button", { name: "Enregistrer et appliquer" });
  await expect(appliquer).toBeDisabled();

  await reseau.getByRole("radio", { name: /^PXE Tools/ }).click();
  await expect(reseau.getByText("Deux serveurs DHCP sur le même réseau provoquent des coupures.", { exact: false })).toBeVisible();
  await sansDebordement(page);
  await expect(appliquer, "la confirmation et les adresses manquent").toBeDisabled();

  await reseau.getByRole("radio", { name: /^Personne/ }).click();
  await appliquer.click();
  const fenetre = page.getByRole("alertdialog", { name: "Changer le démarrage par le réseau ?" });
  await expect(fenetre).toContainText("Les appareils ne pourront plus démarrer par le réseau.");
  await sansDebordement(page);
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
  await expect(appliquer).toBeFocused();
  expect(demandes).toEqual([]);

  await appliquer.click();
  await fenetre.getByRole("button", { name: "Changer" }).click();
  await expect(page.getByText("La console redémarre pour l’appliquer.")).toBeVisible();
  expect(demandes.map((d) => JSON.parse(d) as object)).toMatchObject([{ role: "console", addresses: [] }]);
});

test("les DNS proposés : un refus du serveur se lit sous le champ, une adresse juste est enregistrée", async ({ page, serveur, surveillance }) => {
  surveillance.tolerer(/status of 4\d\d.*\/admin\/api\/settings\/dns/);
  await ouvrir(page, "/reglages/decouverte", TITRE);
  const decouverte = section(page, "decouverte");
  const dns = decouverte.getByLabel("DNS proposés pour les adresses fixes (facultatif)");
  const enregistrer = decouverte.getByRole("button", { name: "Enregistrer" });
  await dns.fill("999.1.1.1");
  await enregistrer.click();
  await expect(dns).toHaveAttribute("aria-invalid", "true");
  await dns.fill("192.0.2.53, 192.0.2.54");
  await enregistrer.click();
  await expect(page.getByText("Réglage enregistré")).toBeVisible();
  await expect(dns).toHaveValue("192.0.2.53 192.0.2.54");
  const lu = (await (await serveur.api.get("/admin/api/settings")).json()) as { dns: string[] };
  expect(lu.dns).toEqual(["192.0.2.53", "192.0.2.54"]);
});

test("la déconnexion automatique refuse une durée impossible et enregistre une durée juste", async ({ page, serveur }) => {
  await ouvrir(page, "/reglages/acces", TITRE);
  const acces = section(page, "acces");
  const delai = acces.getByLabel("Déconnexion automatique, en minutes");
  const enregistrer = acces.getByRole("button", { name: "Enregistrer" });
  for (const faux of ["0", "9999", "abc"]) {
    await delai.fill(faux);
    await expect(delai).toHaveAttribute("aria-invalid", "true");
    await expect(enregistrer).toBeDisabled();
  }
  await delai.fill("240");
  await enregistrer.click();
  await expect(page.getByText("Réglage enregistré")).toBeVisible();
  const lu = (await (await serveur.api.get("/admin/api/settings")).json()) as { session: { idle_minutes: number } };
  expect(lu.session.idle_minutes).toBe(240);
});

test("remplacer le certificat : chaque origine tient à 320 px, un faux certificat est refusé", async ({ page, surveillance }) => {
  surveillance.tolerer(/status of 4\d\d.*\/admin\/api\/settings\/certificate/);
  await page.setViewportSize({ width: 320, height: 720 });
  await dossierInstalle(page);
  await ouvrir(page, "/reglages/acces", TITRE);
  const bouton = page.getByRole("button", { name: "Remplacer…" });
  await bouton.click();
  const fenetre = page.getByRole("dialog", { name: "Remplacer le certificat" });
  const remplacer = fenetre.getByRole("button", { name: "Remplacer" });
  for (const origine of ["Let’s Encrypt, certificat d’essai", "L’autorité de mon entreprise (ACME)", "J’ai déjà un certificat"]) {
    await fenetre.getByRole("radio", { name: origine }).click();
    await expect(remplacer).toBeDisabled();
    await sansDebordement(page);
  }
  await fenetre.getByLabel("Certificat et chaîne (PEM)").fill("pas un certificat");
  await fenetre.getByLabel("Clé privée (PEM)").fill("pas une clé");
  await remplacer.click();
  await expect(fenetre.getByRole("alert").first()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
  await expect(bouton).toBeFocused();
});

test("le port de la console s’essaie avant d’être gardé", async ({ page }) => {
  const depart = { port: 8443, http_port: 8080, direct: true, trial: null };
  let trial: object | null = null;
  await modifierReponse<object>(page, "/admin/api/settings/console-port", (r) => ({ ...r, ...depart, trial }));
  const demandes = await jouer(page, "POST", "/admin/api/settings/console-port", { ...depart });
  await ouvrir(page, "/reglages/acces", TITRE);
  const acces = section(page, "acces");
  const port = acces.getByLabel("Port de la console");
  const essayer = acces.getByRole("button", { name: "Essayer" });
  await port.fill("8080");
  await expect(acces.getByText("Le port 8080 sert déjà au démarrage des appareils.")).toBeVisible();
  await expect(essayer).toBeDisabled();
  await port.fill("9443");
  await expect(acces.getByText("Autorisez d’abord le port 9443")).toBeVisible();
  trial = { port: 9443, seconds_left: 90, mine: true };
  await essayer.click();
  await expect(acces.getByText("Le port 9443 est ouvert à l’essai pendant deux minutes.")).toBeVisible();
  await expect(acces.getByRole("link", { name: "Ouvrir le port 9443" })).toHaveAttribute("href", /:9443\/settings\/console$/);
  await expect(acces.getByRole("button", { name: "Annuler l’essai" })).toBeVisible();
  expect(demandes.map((d) => JSON.parse(d) as object)).toEqual([{ port: 9443 }]);
});

test("un port déjà pris se dit, et la console garde le sien", async ({ page, serveur, surveillance }) => {
  surveillance.tolerer(/status of 409/);
  // Un autre programme tient le port : c’est le vrai serveur qui refuse de l’ouvrir.
  const occupant = createServer();
  await new Promise<void>((pret) => occupant.listen(0, "127.0.0.1", pret));
  await dossierInstalle(page);
  const pris = String((occupant.address() as AddressInfo).port);
  await ouvrir(page, "/reglages/acces", TITRE);
  const acces = section(page, "acces");
  await acces.getByLabel("Port de la console").fill(pris);
  await acces.getByRole("button", { name: "Essayer" }).click();
  await expect(acces.getByRole("alert")).toContainText(`La console reste sur le port ${new URL(serveur.origine).port}.`);
  await page.setViewportSize({ width: 320, height: 720 });
  await sansDebordement(page);
  await new Promise((fini) => occupant.close(fini));
});

test("derrière un proxy, le port ne se change pas", async ({ page }) => {
  await modifierReponse<object>(page, "/admin/api/settings/console-port", (r) => ({ ...r, direct: false, trial: null }));
  await ouvrir(page, "/reglages/acces", TITRE);
  const acces = section(page, "acces");
  await expect(acces.getByText("Vous passez par un proxy.")).toBeVisible();
  await expect(acces.getByLabel("Port de la console")).toHaveCount(0);
});

test("iPXE se propose dans le menu, et la clé Secure Boot ne se renouvelle qu’après confirmation", async ({ page, serveur }) => {
  await ouvrir(page, "/reglages/menu-demarrage", TITRE);
  const menu = section(page, "menu-demarrage");
  const ipxe = menu.getByRole("switch", { name: "Proposer iPXE dans le menu" });
  const avant = await ipxe.isChecked();
  await ipxe.click();
  await expect(ipxe).toBeChecked({ checked: !avant });
  const lu = (await (await serveur.api.get("/admin/api/settings")).json()) as { ipxe: boolean };
  expect(lu.ipxe).toBe(!avant);

  const demandes: string[] = [];
  page.on("request", (r) => r.method() === "POST" && demandes.push(new URL(r.url()).pathname));
  const renouvellement = "/admin/api/settings/secure-boot/renew";
  const bouton = menu.getByRole("button", { name: "Renouveler…" });
  await bouton.click();
  const fenetre = page.getByRole("alertdialog", { name: "Renouveler la clé Secure Boot ?" });
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
  await expect(bouton).toBeFocused();
  expect(demandes).not.toContain(renouvellement);
  await bouton.click();
  await fenetre.getByRole("button", { name: "Renouveler la clé" }).click();
  await expect(page.getByText("Demande enregistrée")).toBeVisible();
  expect(demandes).toContain(renouvellement);
});

for (const { bouton, titre, action, chemin } of [
  { bouton: "Effacer l’inventaire…", titre: "Effacer l’inventaire ?", action: "Effacer l’inventaire", chemin: "/admin/api/settings/reset-inventory" },
  { bouton: "Réinitialiser…", titre: "Réinitialiser PXE Tools ?", action: "Tout réinitialiser", chemin: "/settings/factory-reset" },
])
  test(`zone de danger : « ${titre} » exige le mot exact`, async ({ page }) => {
    // Jouée : la vraie demande viderait la base que les autres essais lisent.
    const demandes = await jouer(page, "POST", chemin, { jobs: [] });
    await page.route((adresse) => adresse.pathname === "/init", (route) => route.fulfill({ contentType: "text/html", body: "<title>Assistant</title>" }));
    await page.setViewportSize({ width: 320, height: 720 });
    await dossierInstalle(page);
    await ouvrir(page, "/reglages/danger", TITRE);
    const declencheur = page.getByRole("button", { name: bouton });
    await declencheur.click();
    const fenetre = page.getByRole("alertdialog", { name: titre });
    const confirmer = fenetre.getByRole("button", { name: action, exact: true });
    const champ = fenetre.getByRole("textbox", { name: /^Saisissez REINITIALISER/ });
    await sansDebordement(page);
    await expect(confirmer).toBeDisabled();
    await champ.fill("reinitialiser");
    await expect(confirmer).toBeDisabled();
    await page.keyboard.press("Escape");
    await expect(fenetre).toBeHidden();
    await expect(declencheur).toBeFocused();
    await declencheur.click();
    await expect(champ, "le mot ne reste pas saisi").toHaveValue("");
    await champ.fill("REINITIALISER");
    expect(demandes).toEqual([]);
    await confirmer.click();
    await expect.poll(() => demandes.length).toBe(1);
    expect(demandes[0]).toContain("REINITIALISER");
  });

test("les mises à jour : la version proposée, ses notes, puis l’installation et le redémarrage confirmés", async ({ page }) => {
  // Le serveur d’essai n’est pas installé par un paquet : il ne propose pas cette section.
  await modifierReponse<{ sections: string[] }>(page, "/admin/api/me", (moi) => ({ ...moi, sections: [...moi.sections, "updates"] }));
  await jouer(page, "GET", "/settings/updates/status", {
    phase: "idle", available: true, message: "Une mise à jour est disponible.", blockers: [{ title: "Installation en cours", href: "/", app: "/activite", detail: "atelier-05" }],
    progress: null, reboot_required: true, release_notes: "https://example.test/notes", installed: { "pxe-tools": "1.0.0" }, candidates: { "pxe-tools": "1.1.0" },
    plan: "plan-montre", channel: "stable", checked_at: 1_790_000_000, auto_check: true,
  });
  const demandes = await jouer(page, "POST", "/settings/updates", {});
  await page.setViewportSize({ width: 320, height: 720 });
  await dossierInstalle(page);
  await ouvrir(page, "/reglages/mises-a-jour", TITRE);
  const majs = section(page, "mises-a-jour");
  await expect(majs.getByText("Une mise à jour est disponible.")).toBeVisible();
  await expect(majs.getByText("État des services")).toBeVisible();
  await sansDebordement(page);

  await majs.getByRole("button", { name: "Voir la mise à jour" }).click();
  const installer = page.getByRole("alertdialog", { name: "Installer la mise à jour ?" });
  await expect(installer).toContainText("PXE Tools : 1.0.0 → 1.1.0");
  await sansDebordement(page);
  await installer.getByRole("button", { name: "Installer" }).click();
  await expect(installer).toBeHidden();

  const redemarrer = majs.getByRole("button", { name: "Redémarrer…" });
  await redemarrer.click();
  const fenetre = page.getByRole("alertdialog", { name: "Redémarrer le serveur ?" });
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
  await expect(redemarrer).toBeFocused();
  await redemarrer.click();
  await fenetre.getByRole("button", { name: "Redémarrer" }).click();
  await expect(page.getByText("Redémarrage demandé")).toBeVisible();
  // La console lance aussi sa recherche automatique en s’ouvrant.
  expect(demandes.map((d) => Object.fromEntries(new URLSearchParams(d))).filter((d) => d.action !== "auto")).toEqual([{ action: "install", plan: "plan-montre" }, { action: "reboot" }]);
});
