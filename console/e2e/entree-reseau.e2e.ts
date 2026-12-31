// SPDX-License-Identifier: AGPL-3.0-only
/** L’usage, puis le réseau : rien n’est appliqué ici, seulement gardé pour la dernière étape. */
import { expect, testNeuf, type Page } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { ETH0, ETH1, brancher, creerCompte } from "./outils/premier-demarrage.ts";

const USAGE = "Que voulez-vous faire avec TWT Deploy ?";
const RESEAU = "Qui donne les adresses sur votre réseau ?";
const ADRESSE_RESEAU = "/init/network?usage=reseau";

const test = testNeuf.extend<{ compte: Page }>({
  compte: async ({ page }, use) => {
    await creerCompte(page);
    await use(page);
  },
});

const continuer = (page: Page) => page.getByRole("button", { name: "Continuer", exact: true });

/** Retient le prochain envoi et répond à la place du serveur, qui refuserait une prise absente de la machine d’essai. */
async function intercepter(page: Page, reponse: { status: number; json: unknown } = { status: 200, json: { next: "/init/usage" } }) {
  const recu: { demande?: unknown } = {};
  await page.route("**/init/api/network", (r) => {
    recu.demande = r.request().postDataJSON();
    return r.fulfill(reponse);
  });
  return recu;
}

test("l’usage s’ouvre sur téléphone, en clair et en sombre", async ({ compte }) => {
  await verifierOuverture(compte, "/init/usage", USAGE, ouvrirEntree);
});

test("le réseau s’ouvre sur téléphone, en clair et en sombre", async ({ compte }) => {
  await brancher(compte, [ETH0, ETH1]);
  await verifierOuverture(compte, ADRESSE_RESEAU, RESEAU, ouvrirEntree);
});

test("découvrir la console ne demande rien sur le réseau", async ({ compte, neuf }) => {
  await ouvrirEntree(compte, "/init/usage", USAGE);
  await compte.getByRole("button", { name: /^Découvrir la console/ }).click();
  await expect(compte).toHaveURL(/\/init\/done$/);
  expect(neuf.base((b) => b.prepare("SELECT value FROM settings WHERE key='pxe_enabled'").get())?.value ?? "").not.toBe("on");
  // Le choix est gardé, et se reprend.
  await ouvrirEntree(compte, "/init/usage", USAGE);
  await expect(compte.getByRole("button", { name: /^Découvrir la console/ })).toHaveAttribute("aria-current", "true");
});

test("le vrai serveur accepte une de ses prises, ou dit qu’il n’en a pas", async ({ compte }) => {
  await ouvrirEntree(compte, "/init/usage", USAGE);
  await compte.getByRole("button", { name: /^Installer des appareils/ }).click();
  await expect(compte).toHaveURL(/\/init\/network\?usage=reseau$/);
  const { interfaces } = (await (await compte.request.get("/init/api/setup")).json()) as { interfaces: { interface: string; address: string }[] };
  if (interfaces.length === 0) {
    await expect(compte.getByRole("heading", { level: 2 })).toHaveText("Ce serveur n’a pas d’adresse réseau");
    await compte.getByRole("button", { name: "Continuer sans le réseau" }).click();
  } else {
    await expect(compte.getByRole("heading", { level: 2 })).toHaveText(RESEAU);
    const [prise] = interfaces;
    if (interfaces.length > 1) await compte.getByRole("checkbox", { name: `${prise!.interface}, adresse ${prise!.address}` }).check();
    await continuer(compte).click();
  }
  await expect(compte).toHaveURL(/\/init\/done$/);
  // Une réponse gardée ouvre directement l’étape du réseau.
  if (interfaces.length > 0) await ouvrirEntree(compte, "/init/network", RESEAU);
});

test("une reprise redemande l’usage avant le réseau", async ({ compte }) => {
  await ouvrirEntree(compte, "/init/network", USAGE);
  await expect(compte.getByText("Vous reprenez où vous en étiez")).toBeVisible();
});

test("avec la box, une seule prise suffit et les limites partent si on les remplit", async ({ compte }) => {
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await expect(compte.getByText("TWT Deploy répondra sur la prise eth0, adresse 192.0.2.10.")).toBeVisible();
  await compte.getByRole("button", { name: "Limiter à une partie du réseau" }).click();
  await compte.getByLabel("Adresses acceptées").fill("tout");
  await continuer(compte).click();
  await expect(compte.getByText("Exemple : 192.0.2.0/25")).toBeVisible();
  await compte.getByLabel("Adresses acceptées").fill("192.0.2.0/25");
  const recu = await intercepter(compte);
  await continuer(compte).click();
  await expect(compte).toHaveURL(/\/init\/usage$/);
  expect(recu.demande).toEqual({ role: "proxy", networks: ["eth0|192.0.2.10"], clients: "192.0.2.0/25", announcements: "" });
});

test("plusieurs prises : il faut choisir", async ({ compte }) => {
  await brancher(compte, [ETH0, ETH1]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await continuer(compte).click();
  await expect(compte.getByText("Choisissez au moins une prise.")).toBeVisible();
  await compte.getByRole("checkbox", { name: "eth1, adresse 198.51.100.10" }).check();
  await compte.getByRole("radio", { name: /^Un serveur DHCP déjà réglé/ }).check();
  await expect(compte.getByRole("button", { name: "Copier 198.51.100.10" })).toBeVisible();
  const recu = await intercepter(compte);
  await continuer(compte).click();
  await expect(compte).toHaveURL(/\/init\/usage$/);
  expect(recu.demande).toMatchObject({ role: "external", networks: ["eth1|198.51.100.10"] });
});

test("TWT Deploy donne les adresses : plage, avertissement et accord", async ({ compte }) => {
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await compte.getByRole("radio", { name: /^TWT Deploy/ }).check();
  await expect(compte.getByText("Deux serveurs DHCP sur le même réseau provoquent des coupures.")).toBeVisible();
  await compte.getByLabel("Première adresse à donner").fill("192.0.2.100");
  await compte.getByLabel("Dernière adresse à donner").fill("192.0.2.50");
  await continuer(compte).click();
  await expect(compte.getByText("Elle doit venir après la première.")).toBeVisible();
  await expect(compte.getByText("Confirmez pour continuer.")).toBeVisible();
  await compte.getByLabel("Dernière adresse à donner").fill("192.0.2.200");
  await compte.getByRole("checkbox", { name: /^Je confirme/ }).check();
  const recu = await intercepter(compte);
  await continuer(compte).click();
  await expect(compte).toHaveURL(/\/init\/usage$/);
  expect(recu.demande).toMatchObject({ role: "server", dhcp: { first: "192.0.2.100", last: "192.0.2.200", gateway: "", dns: "", confirm: true } });
});

test("sans adresse fixe, TWT Deploy ne peut pas donner les adresses", async ({ compte }) => {
  await brancher(compte, [{ ...ETH0, fixed: false }]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await compte.getByRole("radio", { name: /^TWT Deploy/ }).check();
  await expect(compte.getByText("Donnez d’abord une adresse fixe à ce serveur")).toBeVisible();
  await expect(compte.getByLabel("Première adresse à donner")).toBeHidden();
  await continuer(compte).click();
  await expect(compte).toHaveURL(/usage=reseau$/);
});

test("une prise débranchée se dit, et la nouvelle s’affiche", async ({ compte, surveillance }) => {
  surveillance.tolerer(/status of 422/);
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await brancher(compte, [ETH1]);
  // Le vrai serveur refuse : cette prise n’existe pas sur la machine d’essai.
  await continuer(compte).click();
  await expect(compte.getByRole("alert")).toContainText("Vérifiez la prise réseau");
  await expect(compte.getByText("TWT Deploy répondra sur la prise eth1, adresse 198.51.100.10.")).toBeVisible();
});

test("un serveur muet garde les réponses", async ({ compte, surveillance }) => {
  surveillance.tolerer(/Failed to load resource|ERR_FAILED|NetworkError|due to access control checks/);
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await compte.getByRole("radio", { name: /^TWT Deploy/ }).check();
  await compte.getByLabel("Première adresse à donner").fill("192.0.2.100");
  await compte.getByLabel("Dernière adresse à donner").fill("192.0.2.200");
  await compte.getByRole("checkbox", { name: /^Je confirme/ }).check();
  await compte.route("**/init/api/network", (r) => r.abort());
  await continuer(compte).click();
  await expect(compte.getByRole("alert")).toContainText("Le serveur ne répond pas");
  await expect(compte.getByLabel("Première adresse à donner")).toHaveValue("192.0.2.100");
});

test("une session finie ramène à la connexion, puis ici", async ({ compte, context, surveillance }) => {
  surveillance.tolerer(/status of 401/);
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  await context.clearCookies();
  await continuer(compte).click();
  await expect(compte).toHaveURL(/\/login\?next=%2Finit%2Fnetwork$/);
});

test("tout se fait au clavier", async ({ compte }) => {
  await ouvrirEntree(compte, "/init/usage", USAGE);
  await parcourirAuClavier(compte, [/^Installer des appareils/, /^Découvrir la console/]);
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  // Le premier arrêt est le choix en cours ; les flèches passent de l’un à l’autre.
  await parcourirAuClavier(compte, [/./]);
  await compte.keyboard.press("ArrowDown");
  await expect(compte.getByRole("radio", { name: /^Un serveur DHCP déjà réglé/ })).toBeChecked();
  await parcourirAuClavier(compte, ["Copier 192.0.2.10", "Limiter à une partie du réseau", "Retour", "Continuer"]);
});

test("le mode serveur DHCP se choisit et s’enregistre au clavier", async ({ compte }) => {
  await brancher(compte, [ETH0]);
  await ouvrirEntree(compte, ADRESSE_RESEAU, RESEAU);
  const radio = (nom: RegExp) => compte.getByRole("radio", { name: nom });
  await compte.keyboard.press("Tab");
  await expect(radio(/^Ma box/)).toBeFocused();
  await compte.keyboard.press("ArrowDown");
  await expect(radio(/^Un serveur DHCP/)).toBeChecked();
  await compte.keyboard.press("ArrowDown");
  await expect(radio(/^TWT Deploy/)).toBeChecked();
  for (const [label, valeur] of [
    ["Première adresse à donner", "192.0.2.100"],
    ["Dernière adresse à donner", "192.0.2.200"],
    ["Passerelle", "192.0.2.1"],
    ["Serveurs DNS", "192.0.2.1 192.0.2.2"],
  ] as const) {
    await compte.keyboard.press("Tab");
    await expect(compte.getByRole("textbox", { name: label })).toBeFocused();
    await compte.keyboard.type(valeur);
  }
  await compte.keyboard.press("Tab");
  const accord = compte.getByRole("checkbox", { name: /^Je confirme/ });
  await expect(accord).toBeFocused();
  await compte.keyboard.press("Space");
  await expect(accord).toBeChecked();
  await parcourirAuClavier(compte, ["Retour", "Continuer"]);
  const recu = await intercepter(compte);
  await compte.keyboard.press("Enter");
  await expect(compte).toHaveURL(/\/init\/usage$/);
  expect(recu.demande).toEqual({
    role: "server", networks: ["eth0|192.0.2.10"], clients: "", announcements: "",
    dhcp: { first: "192.0.2.100", last: "192.0.2.200", gateway: "192.0.2.1", dns: "192.0.2.1 192.0.2.2", confirm: true },
  });
});
