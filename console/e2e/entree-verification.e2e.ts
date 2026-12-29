// SPDX-License-Identifier: AGPL-3.0-only
/** Relire, puis appliquer : le premier démarrage se termine ici, contre le vrai serveur. */
import { expect, testNeuf, type Page } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { choisirReseau, creerCompte, remplacerEtat } from "./outils/premier-demarrage.ts";

const TITRE = "Vérifiez, puis appliquez";
const ROUTE = "/init/done";

const test = testNeuf.extend<{ decouverte: Page }>({
  decouverte: async ({ page }, use) => {
    await creerCompte(page);
    await choisirReseau(page, { role: "console" });
    await use(page);
  },
});

const appliquer = (page: Page) => page.getByRole("button", { name: "Appliquer et ouvrir la console" });
const options = (page: Page) => page.getByRole("button", { name: /^Options avancées/ });

const SERVEUR_DHCP = { role: "server", networks: ["eth0|192.0.2.10"], clients: "", announcements: "", dhcp: { first: "192.0.2.100", last: "192.0.2.200", gateway: "192.0.2.1", dns: "192.0.2.1 192.0.2.2" } };

test("s’ouvre sur téléphone, en clair et en sombre", async ({ decouverte }) => {
  await remplacerEtat(decouverte, () => ({ network: SERVEUR_DHCP }));
  await verifierOuverture(decouverte, ROUTE, TITRE, ouvrirEntree);
});

test("applique le choix de découvrir la console, puis l’ouvre", async ({ decouverte, neuf }) => {
  await ouvrirEntree(decouverte, ROUTE, TITRE);
  await expect(decouverte.getByText("Démarrage par le réseau désactivé")).toBeVisible();
  await expect(decouverte.getByRole("list", { name: "Étapes" })).not.toContainText("Réseau");
  await appliquer(decouverte).click();
  await expect(decouverte).toHaveURL(/\/app\/$/);
  await expect(decouverte.getByRole("heading", { level: 1 })).toBeVisible();
  expect(neuf.base((b) => b.prepare("SELECT value FROM settings WHERE key='wizard_completed'").get())?.value).toBe("1");
  // L’assistant est fermé : son adresse mène à la console.
  for (const adresse of ["/init", ROUTE]) {
    await decouverte.goto(adresse);
    await expect(decouverte).toHaveURL(/\/app\/$/);
  }
});

test("applique le réseau d’une vraie prise, ou le montre si la machine n’en a pas", async ({ page, neuf }) => {
  await creerCompte(page);
  const { interfaces } = (await (await page.request.get("/init/api/setup")).json()) as { interfaces: { interface: string; address: string }[] };
  const [prise] = interfaces;
  if (!prise) {
    await choisirReseau(page, { role: "console" });
    await remplacerEtat(page, () => ({ network: SERVEUR_DHCP }));
  } else await choisirReseau(page, { role: "proxy", networks: [`${prise.interface}|${prise.address}`] });
  await ouvrirEntree(page, ROUTE, TITRE);
  await expect(page.getByText("Alpine Linux")).toBeVisible();
  if (!prise) {
    await expect(page.getByText("Données par TWT Deploy, de 192.0.2.100 à 192.0.2.200")).toBeVisible();
    return;
  }
  await expect(page.getByRole("definition").filter({ hasText: prise.address })).toBeVisible();
  await appliquer(page).click();
  await expect(page).toHaveURL(/\/app\/$/);
  // Le réseau attend Alpine : rien n’est encore annoncé aux appareils.
  const reglages = neuf.base((b) => b.prepare("SELECT key, value FROM settings WHERE key IN ('pxe_enabled','rust_wizard_pending_activation') ORDER BY key").all());
  expect(reglages[0]).toMatchObject({ key: "pxe_enabled", value: "off" });
  expect(String(reglages[1]?.value)).toContain(prise.address);
});

test("des réglages changés ailleurs se relisent avant d’être appliqués", async ({ decouverte, neuf, surveillance }) => {
  surveillance.tolerer(/status of 409/);
  await ouvrirEntree(decouverte, ROUTE, TITRE);
  neuf.base((b) => b.exec("INSERT INTO settings(key,value) VALUES('iso_storage_path','/srv/autre') ON CONFLICT(key) DO UPDATE SET value=excluded.value"));
  await appliquer(decouverte).click();
  await expect(decouverte.getByRole("alert")).toContainText("Des réglages ont changé depuis l’étape précédente");
  await expect(options(decouverte)).toHaveText(/^Options avancées : dossier des ISO/);
  neuf.base((b) => b.exec("UPDATE settings SET value='' WHERE key='iso_storage_path'"));
  await decouverte.reload();
  await appliquer(decouverte).click();
  await expect(decouverte).toHaveURL(/\/app\/$/);
});

test("un serveur muet n’efface rien, et l’envoi se refait", async ({ decouverte, surveillance }) => {
  surveillance.tolerer(/Failed to load resource|ERR_FAILED|NetworkError|due to access control checks/);
  await ouvrirEntree(decouverte, ROUTE, TITRE);
  await decouverte.route("**/init/api/complete", (r) => r.abort());
  await appliquer(decouverte).click();
  await expect(decouverte.getByRole("alert")).toContainText("Le serveur ne répond pas");
  await decouverte.unroute("**/init/api/complete");
  await appliquer(decouverte).click();
  await expect(decouverte).toHaveURL(/\/app\/$/);
});

test("Ansible ne se propose que s’il est installé", async ({ decouverte }) => {
  const etat = { ansible: false, ansible_available: false };
  await remplacerEtat(decouverte, (e) => ({ options: { ...(e.options as object), ...etat } }));
  await ouvrirEntree(decouverte, ROUTE, TITRE);
  await options(decouverte).click();
  await expect(decouverte.getByText("/media/inbox")).toBeVisible();
  await expect(decouverte.getByRole("switch", { name: "Ansible" })).toBeHidden();
  etat.ansible_available = true;
  await decouverte.route("**/init/api/options", async (r) => {
    Object.assign(etat, r.request().postDataJSON());
    await r.fulfill({ json: {} });
  });
  await decouverte.reload();
  await options(decouverte).click();
  await decouverte.getByRole("switch", { name: "Ansible" }).click();
  await expect(options(decouverte)).toHaveText("Options avancées : Ansible");
});

test("un dossier se parcourt, se crée et se choisit", async ({ decouverte }) => {
  // Les emplacements appartiennent à root sur un vrai serveur : la machine d’essai n’en a pas.
  const vide = { parent: null, selectable: false, can_create: false, selection_reason: null, directories: [], truncated: false };
  const dossiers: Record<string, object> = {
    "": { ...vide, path: null, directories: [{ name: "/mnt", path: "/mnt", unavailable: null, note: null }, { name: "/media", path: "/media", unavailable: "La console ne peut pas ouvrir ce dossier.", note: null }] },
    "/mnt": { ...vide, path: "/mnt", can_create: true, selection_reason: "Le fichier d’autorisation manque." },
    "/mnt/iso": { ...vide, path: "/mnt/iso", parent: "/mnt", selectable: true },
  };
  await decouverte.route("**/settings/images/storage/browse**", (r) => r.fulfill({ json: dossiers[new URL(r.request().url()).searchParams.get("path") ?? ""] }));
  let demande: string | null = null;
  await decouverte.route("**/settings/images/storage/create", (r) => {
    demande = r.request().postData();
    return r.fulfill({ status: 202, json: { id: 7, path: "/mnt/iso" } });
  });
  await decouverte.route("**/jobs/7/status", (r) => r.fulfill({ json: { found: true, status: "success", message: "" } }));
  let choix: unknown;
  await decouverte.route("**/init/api/options", (r) => {
    choix = r.request().postDataJSON();
    return r.fulfill({ json: {} });
  });

  await ouvrirEntree(decouverte, ROUTE, TITRE);
  await options(decouverte).click();
  await decouverte.getByRole("button", { name: "Changer…" }).click();
  const fenetre = decouverte.getByRole("dialog", { name: "Changer le dossier d’import" });
  await expect(fenetre.getByText("La console ne peut pas ouvrir ce dossier.")).toBeVisible();
  await fenetre.getByRole("button", { name: "/mnt" }).click();
  await expect(fenetre.getByRole("button", { name: "Choisir ce dossier" })).toBeDisabled();
  await fenetre.getByRole("button", { name: "Créer un dossier ici" }).click();
  await fenetre.getByLabel("Nom du nouveau dossier").fill(".cache");
  await expect(fenetre.getByText("Sans barre oblique, et sans point au début.")).toBeVisible();
  await fenetre.getByLabel("Nom du nouveau dossier").fill("iso");
  await fenetre.getByRole("button", { name: "Créer", exact: true }).click();
  await expect(fenetre.getByText("/mnt/iso")).toBeVisible();
  expect(demande).toBe("parent=%2Fmnt&name=iso");
  await fenetre.getByRole("button", { name: "Choisir ce dossier" }).click();
  await expect(fenetre).toBeHidden();
  expect(choix).toEqual({ directory: "/mnt/iso" });
});

test("un dossier refusé par le serveur se dit dans la fenêtre", async ({ decouverte, surveillance }) => {
  surveillance.tolerer(/status of 422/);
  await decouverte.route("**/settings/images/storage/browse**", (r) => r.fulfill({ json: { path: "/etc", parent: null, selectable: true, can_create: false, selection_reason: null, directories: [], truncated: false } }));
  await remplacerEtat(decouverte, (e) => ({ options: { ...(e.options as object), directory: "/etc" } }));
  await ouvrirEntree(decouverte, ROUTE, TITRE);
  await options(decouverte).click();
  await decouverte.getByRole("button", { name: "Changer…" }).click();
  await decouverte.getByRole("button", { name: "Choisir ce dossier" }).click();
  await expect(decouverte.getByRole("dialog").getByRole("alert")).toContainText("Vérifiez le montage");
});

test("tout se fait au clavier", async ({ decouverte }) => {
  await remplacerEtat(decouverte, (e) => ({ options: { ...(e.options as object), ansible_available: true } }));
  await ouvrirEntree(decouverte, ROUTE, TITRE);
  await parcourirAuClavier(decouverte, [/^Options avancées/]);
  await decouverte.keyboard.press("Enter");
  await parcourirAuClavier(decouverte, ["Changer…", "Ansible", "Relier…", "Retour", "Appliquer et ouvrir la console"]);
});
