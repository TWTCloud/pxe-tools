// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import type { ApplicationCatalogue, ApplicationInstallee, Famille, FicheAppareil, Moi, OptionsInstallation } from "../src/api/types.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvrir, saisirSecret, sansDebordement } from "./outils/controles.ts";
import { expect, surveiller, test, type Page } from "./outils/essai.ts";
import { colle } from "./outils/presse-papiers.ts";
import { NOM_NON_LOCAL, ouvrirRelais } from "./outils/relais.ts";
import { jouer, modifierReponse } from "./outils/reponses.ts";

const catalogue = ["nextcloud", "dolibarr", "docuseal"].map((id) =>
  JSON.parse(readFileSync(new URL(`../../modules/applications/catalogue/${id}/application.json`, import.meta.url), "utf8")) as ApplicationCatalogue);
const app: ApplicationInstallee = {
  id: 81, name: "Nextcloud", application: "nextcloud", version: "33.0.12", address: "https://fichiers.exemple.test",
  status: "success", operation: "install", step: "controle", step_status: "ok", reason: null,
  last_backup: "/var/lib/pxe-tools-applications/backups/exemple.tar", last_backup_at: "2026-12-27T15:00:00Z",
  initial_access_available: true,
  access_expires_at: new Date(Date.now() + 24 * 60 * 60_000).toISOString(),
  target_version: null, kept: false, steps: [], ended_at: null,
};

test("l’assistant propose une étape facultative et transmet les champs de l’application", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const api = `/admin/api/devices/${id}`;
  await modifierReponse<FicheAppareil>(page, api, (fiche) => ({
    ...fiche, inventory: fiche.inventory && { ...fiche.inventory, memory_modules: [], memory_bytes: 2 ** 30 },
  }));
  await modifierReponse<OptionsInstallation>(page, `${api}/install-options`, (options) => ({ ...options, applications: catalogue }));
  const demandes = await jouer(page, "POST", `${api}/install/debian`, { action_id: "99" });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).press("Enter");
  await page.getByRole("button", { name: /nvme0n1/ }).press("Enter");
  await page.getByRole("combobox", { name: "Modèle d’installation" }).press("Enter");
  await page.getByRole("option", { name: /^Debian 13 · Standard/ }).press("Enter");
  await page.getByRole("button", { name: "Continuer" }).press("Enter");
  await expect(page.getByRole("heading", { name: "Applications", exact: true })).toBeFocused();
  await expect(page.getByText("Fichiers et agendas partagés")).toBeVisible();
  await expect(page.getByText("Devis, factures et clients")).toBeVisible();
  await expect(page.getByText("Faire signer des documents")).toBeVisible();
  await expect(page.getByText("2 Go de mémoire et 20 Go de disque conseillés")).toBeVisible();
  await expect(page.getByText("La machine a moins de mémoire que conseillé.").first()).toBeVisible();
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).press("Enter");
  await expect(page.getByRole("heading", { name: "Installer Debian 13.7.0 ?" })).toBeFocused();
  await page.getByRole("button", { name: "Retour" }).press("Enter");
  await page.getByRole("checkbox", { name: "Nextcloud" }).press("Space");
  await page.getByLabel("Adresse de l’application", { exact: true }).fill("fichiers.exemple.test");
  await expect(page.getByText("Cette adresse doit mener à la machine avant l’installation.")).toBeVisible();
  await page.getByLabel("Identifiant de connexion").fill("exemple");
  await page.getByLabel("Nom de la première personne").fill("Compte exemple");
  await page.getByLabel("Adresse e-mail de la première personne").fill("exemple@exemple.test");
  const reglages = page.getByRole("button", { name: "Réglages de Nextcloud" });
  const emails = page.getByRole("button", { name: "Envoi des e-mails" });
  const quota = page.getByRole("spinbutton", { name: "Espace par personne (Go)" });
  const suite = page.getByRole("button", { name: "Vérifier avant d’installer" });
  await expect(reglages).toHaveAttribute("aria-expanded", "false");
  await expect(emails).toHaveAttribute("aria-expanded", "false");
  await expect(quota).toBeHidden();
  const acces = page.getByRole("combobox", { name: "Accès à l’application" });
  await acces.press("Enter");
  await expect(page.getByRole("option", { name: /Réseau local/ })).toContainText("L’application est accessible sur votre réseau local.");
  await expect(page.getByRole("option", { name: /Derrière un serveur web existant/ })).toContainText("Votre serveur web reçoit et transmet les connexions");
  await page.keyboard.press("Escape");
  await reglages.press("Enter");
  await expect(page.getByText("0 signifie sans limite.")).toBeVisible();
  await quota.fill("-1");
  await reglages.press("Enter");
  await expect(quota).toBeHidden();
  await suite.press("Enter");
  await expect(reglages).toHaveAttribute("aria-expanded", "true");
  await expect(quota).toBeFocused();
  expect(await quota.evaluate((champ: HTMLInputElement) => champ.validity.rangeUnderflow)).toBe(true);
  await expect(emails).toHaveAttribute("aria-expanded", "false");
  await quota.fill("0");
  await page.getByRole("checkbox", { name: "Agenda" }).press("Space");
  await emails.press("Enter");
  await page.getByLabel("Mot de passe de messagerie").fill("valeur-fictive");
  await expect(page.getByLabel("Mot de passe de messagerie")).toHaveAttribute("type", "password");
  await sansDebordement(page);
  await suite.press("Enter");
  await expect(page.getByRole("definition").filter({ hasText: /^Nextcloud$/ })).toBeVisible();
  await page.getByRole("checkbox", { name: /^J’ai compris que/ }).press("Space");
  await page.getByRole("button", { name: "Effacer le disque et installer" }).press("Enter");
  await expect(page).toHaveURL(new RegExp(`#/appareils/${id}$`));
  expect(JSON.parse(demandes[0]!)).toMatchObject({ applications: [
    { application: "nextcloud", settings: { hostname: "fichiers.exemple.test", calendar: true, smtp_password: "valeur-fictive" } },
  ] });
});

test("l’assistant indique quel module installer et permet de continuer", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const message = "Installez le module Ansible depuis les réglages de TWT Deploy.";
  await modifierReponse<OptionsInstallation>(page, `/admin/api/devices/${id}/install-options`, (options) => ({
    ...options, applications: [], applications_error: message,
  }));
  await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await page.getByRole("combobox", { name: "Modèle d’installation" }).click();
  await page.getByRole("option", { name: /^Debian 13 · Standard/ }).click();
  await page.getByRole("button", { name: "Continuer" }).click();
  await expect(page.getByText(message)).toBeVisible();
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
  await expect(page.getByRole("heading", { name: "Installer Debian 13.7.0 ?" })).toBeVisible();
});

test("l’étape Applications suit la compatibilité serveur pour toutes les familles", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const compatibles = new Set(["debian", "ubuntu", "fedora"]);
  const noms: Record<Exclude<Famille, "debian" | "windows" | "alpine">, string> = {
    ubuntu: "Ubuntu Server", fedora: "Fedora Server", oracle: "Oracle Linux", rhel: "Red Hat Enterprise Linux",
    opensuse: "openSUSE Leap", sles: "SUSE Linux Enterprise Server", "xcp-ng": "XCP-ng",
    proxmox: "Proxmox VE", "proxmox-backup": "Proxmox Backup Server",
    almalinux: "AlmaLinux", rocky: "Rocky Linux", centos: "CentOS Stream",
  };
  const linux = (Object.keys(noms) as (keyof typeof noms)[]).map((id) => ({ id, nom: noms[id] }));
  await modifierReponse<OptionsInstallation>(page, `/admin/api/devices/${id}/install-options`, (options) => ({
    ...options,
    applications: catalogue,
    debian: { ...options.debian, images: [
      { id: "debian-13", series: "trixie", version: "13.7", applications_unavailable: null },
      { id: "debian-13-refuse", series: "trixie", version: "13.8", applications_unavailable: "Cette image est indisponible pour les applications." },
      { id: "debian-12", series: "bookworm", version: "12", applications_unavailable: "Choisissez Debian 13." },
    ] },
    linux: { ...options.linux!, models: [], images: linux.map(({ id }) => ({
      id, family: id, version: id === "ubuntu" ? "26.04" : id === "fedora" ? "45" : "10",
      applications_unavailable: compatibles.has(id) ? null : "Les applications sont indisponibles pour ce système.",
    })) },
    windows: { languages: [], replaces: null, models: [
      { id: "windows", name: "Windows", label: "Windows 11", server: false, evaluation: false, iso: true },
    ] },
  }));
  await page.setViewportSize({ width: 1440, height: 900 });
  await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
  const etapes = page.getByRole("list", { name: "Étapes" });
  for (const choix of [
    { nom: "Debian 13.7", compatible: true },
    { nom: "Debian 13.8", compatible: false },
    { nom: "Debian 12", compatible: false },
    { nom: "Windows 11", compatible: false },
    ...linux.map(({ id, nom }) => ({ nom, compatible: compatibles.has(id) })),
  ]) {
    await page.getByRole("button", { name: new RegExp(`^${choix.nom}\\b`) }).click();
    await expect(etapes.getByText("Applications", { exact: true }), choix.nom).toHaveCount(choix.compatible ? 1 : 0);
    await etapes.getByRole("button", { name: /^Système/ }).click();
  }
});

test("Ubuntu propose le catalogue et Rocky Linux explique son indisponibilité", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const api = "/admin/api/devices/" + id;
  const raison = "Compose est absent des dépôts officiels. Vous pouvez choisir un playbook Ansible.";
  await modifierReponse<OptionsInstallation>(page, api + "/install-options", (options) => ({
    ...options,
    applications: catalogue,
    ansible: { mode: "local", playbooks: [] },
    linux: {
      ...options.linux!,
      ansible_ready: true,
      images: [
        { id: "ubuntu-26.04", family: "ubuntu", version: "26.04", applications_unavailable: null, supports_ansible: true },
        { id: "rocky-10", family: "rocky", version: "10", applications_unavailable: raison, supports_ansible: true },
      ],
      models: [],
    },
  }));
  await ouvrir(page, "/appareils/" + id + "/installer", "Installer un système");
  await page.getByRole("button", { name: /Rocky Linux 10/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await expect(page.getByText(raison)).toBeVisible();
  await expect(page.getByRole("button", { name: "Vérifier avant d’installer" })).toBeVisible();
  const avance = page.getByRole("button", { name: "Avancé : configuration Ansible" });
  await avance.click();
  await expect(avance).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("radio", { name: "Choisir le playbook et les variables" })).toBeVisible();

  // La même adresse ne recharge pas la page dans Chromium et Firefox.
  await page.reload();
  await page.getByRole("button", { name: /Ubuntu.*26\.04/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await expect(page.getByText(raison)).toHaveCount(0);
  const demandes = await jouer(page, "POST", api + "/install/linux", { action_id: "99" });
  await saisirSecret(page, "Mot de passe", "test-de-console");
  await saisirSecret(page, "Le même mot de passe", "test-de-console");
  await page.getByRole("button", { name: "Continuer" }).click();
  await page.getByRole("checkbox", { name: "Nextcloud" }).check();
  await page.getByLabel("Adresse de l’application", { exact: true }).fill("fichiers.exemple.test");
  await page.getByLabel("Identifiant de connexion").fill("exemple");
  await page.getByLabel("Nom de la première personne").fill("Compte exemple");
  await page.getByLabel("Adresse e-mail de la première personne").fill("exemple@exemple.test");
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
  await page.getByRole("checkbox", { name: /^J’ai compris que/ }).check();
  await page.getByRole("button", { name: "Effacer le disque et installer" }).click();
  await expect.poll(() => demandes.map((body) => JSON.parse(body))).toMatchObject([
    { image: "ubuntu-26.04", applications: [{ application: "nextcloud" }] },
  ]);
});

test("la fiche montre l’étape pendant l’opération, puis l’état et l’accès disponibles", async ({ page }) => {
  let item: ApplicationInstallee = { ...app, address: null, status: "running", step: "base", step_status: "en_cours" };
  await page.route("**/admin/api/devices/6/applications", (route) => route.fulfill({ json: { items: [item], ready: true } }));
  await ouvrir(page, "/appareils/6", "atelier-06");
  const barre = page.getByRole("meter", { name: "Avancement de l’installation" });
  await expect(barre).toHaveAttribute("aria-valuenow", "20");
  await expect(page.getByRole("heading", { name: "Tout est prêt" })).toHaveCount(0);
  item = { ...item, status: "interrupted", step: "application", reason: "Le worker a redémarré." };
  await page.reload();
  await expect(page.getByText("Opération interrompue")).toBeVisible();
  await expect(barre).toHaveAttribute("aria-valuenow", "40");
  await expect(page.getByText("Arrêtée à l’étape Application")).toBeVisible();
  await expect(page.getByText("Le serveur TWT Deploy a redémarré pendant l’opération. Vérifiez la machine avant de relancer.")).toBeVisible();
  const retry = page.getByRole("button", { name: "Relancer l’installation" });
  const relances = await jouer(page, "POST", "/admin/api/application-installs/" + item.id + "/retry", {});
  await retry.click();
  await expect.poll(() => relances.length).toBe(1);
  item = { ...item, status: "failed", reason: "L’installation a échoué.\nJournal technique sur la machine : /var/lib/pxe-tools-applications/nextcloud.failure.log" };
  await page.reload();
  await expect(page.getByText(/Journal technique sur la machine : \/var\/lib\/pxe-tools-applications\/nextcloud\.failure\.log/)).toBeVisible();
  await expect(barre).toHaveCount(0);
  item = app;
  await page.reload();
  await expect(page.getByRole("heading", { name: "Tout est prêt" })).toBeVisible();
  await expect(page.getByText("En service", { exact: true })).toBeVisible();
  await expect(page.getByRole("region", { name: "Applications" }).locator("time")).toHaveAttribute("datetime", app.access_expires_at!);
  await expect(page.getByText(/^L’accès expire demain à \d\d:\d\d\.$/)).toBeVisible();
  await expect(barre).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Ouvrir l’application" })).toHaveAttribute("href", app.address!);
});

test("l’encadré d’accès disparaît à l’heure prévue", async ({ page }) => {
  const maintenant = new Date();
  const access_expires_at = new Date(+maintenant + 60_000).toISOString();
  await page.clock.install({ time: maintenant });
  await jouer(page, "GET", "/admin/api/devices/6/applications", { items: [{ ...app, access_expires_at }], ready: true });
  await ouvrir(page, "/appareils/6", "atelier-06");
  await expect(page.getByRole("heading", { name: "Tout est prêt" })).toBeVisible();
  await page.clock.fastForward(61_000);
  await expect(page.getByRole("heading", { name: "Tout est prêt" })).toBeHidden();
  await page.getByRole("article").filter({ has: page.getByRole("heading", { name: "Nextcloud" }) })
    .getByRole("button", { name: "Actions", exact: true }).press("Enter");
  await expect(page.getByRole("menuitem", { name: "Réinitialiser l’accès" })).toBeVisible();
});

test("l’ajout d’une application indique comment mettre à jour le catalogue", async ({ page }) => {
  const message = "Mettez à jour le module Ansible ou, avec Docker, l’image de TWT Deploy.";
  await jouer(page, "GET", "/admin/api/devices/6/applications", { items: [], ready: true });
  await jouer(page, "GET", "/admin/api/applications", { items: [], unavailable: message });
  await ouvrir(page, "/appareils/6", "atelier-06");
  await page.getByRole("region", { name: "Applications" }).getByRole("button", { name: "Ajouter" }).click();
  await expect(page.getByText(message)).toBeVisible();
});

test("la fiche d’un serveur existant propose la maintenance et confirme par saisie", async ({ page, browserName }) => {
  if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
  await jouer(page, "GET", "/admin/api/remote-hosts", { items: [{ id: 9, name: "Serveur exemple", address: "192.0.2.9", state: "ready" }] });
  await jouer(page, "GET", "/admin/api/remote-hosts/9/applications", { items: [app], ready: true });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/reglages/serveurs-existants", "Réglages");
  await expect(page.getByRole("heading", { name: "Nextcloud" })).toBeVisible();
  await expect(page.getByText("33.0.12")).toBeVisible();
  await expect(page.getByText("Dernière sauvegarde")).toBeVisible();
  await sansDebordement(page);
  await expect(page.getByRole("link", { name: "Versions et historique" })).toHaveAttribute("href", "#/applications/81");
  const actions = page.getByRole("article").filter({ has: page.getByRole("heading", { name: "Nextcloud" }) })
    .getByRole("button", { name: "Actions", exact: true });
  for (const [command, label] of [["backup", "Sauvegarder"], ["reset-access", "Réinitialiser l’accès"], ["restore", "Restaurer"], ["remove", "Retirer"]] as const) {
    const demandes = await jouer(page, "POST", `/admin/api/application-installs/81/${command}`, {});
    await actions.press("Enter");
    if (command === "remove") await expect(page.getByRole("menu").getByRole("separator")).toBeVisible();
    await page.getByRole("menuitem", { name: label, exact: true }).press("Enter");
    if (command === "restore" || command === "remove" || command === "reset-access") {
      const dialogue = page.getByRole("alertdialog", { name: `${label} Nextcloud ?` });
      const confirmer = dialogue.getByRole("button", { name: label, exact: true });
      if (command !== "reset-access") {
        await expect(confirmer).toBeDisabled();
        await dialogue.getByTitle("Copier").press("Enter");
        const champ = dialogue.getByRole("textbox");
        await expect(champ).toBeFocused();
        await page.keyboard.press("ControlOrMeta+v");
        await expect(champ).toHaveValue("nextcloud");
      }
      await confirmer.press("Enter");
      await expect(dialogue).toBeHidden();
    }
    await expect.poll(() => demandes.map((s) => JSON.parse(s))).toEqual(command === "restore" || command === "remove" ? [{ confirm: "nextcloud" }] : [{}]);
  }
});

test("un compte en lecture ne peut ni ouvrir l’accès ni demander une opération", async ({ page }) => {
  await modifierReponse<Moi>(page, "/admin/api/me", (moi) => ({
    ...moi, permissions: moi.permissions.filter((droit) => !["applications.access", "applications.write"].includes(droit)),
  }));
  await jouer(page, "GET", "/admin/api/devices/6/applications", { items: [app], ready: true });
  await ouvrir(page, "/appareils/6", "atelier-06");
  await expect(page.getByRole("heading", { name: "Nextcloud" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Afficher l’accès" })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Applications" }).getByRole("button", { name: "Actions", exact: true })).toHaveCount(0);
});

test("l’adresse, l’identifiant et le mot de passe se copient au clavier en HTTP sur le réseau local", async ({ browser, serveur }) => {
  const relais = await ouvrirRelais(serveur.origine, serveur.cookie);
  const origine = `http://${NOM_NON_LOCAL}`;
  const contexte = await browser.newContext({ baseURL: origine, proxy: { server: relais.adresse },
    storageState: { cookies: [], origins: [] }, viewport: { width: 320, height: 720 } });
  try {
    const page: Page = await contexte.newPage();
    const erreurs = surveiller(page, origine);
    await jouer(page, "GET", "/admin/api/devices/6/applications", { items: [app], ready: true });
    const lectures = await jouer(page, "POST", "/admin/api/application-installs/81/access", { login: "exemple", password: "acces-fictif" });
    await ouvrir(page, "/appareils/6", "atelier-06");
    expect(await page.evaluate(() => [window.isSecureContext, typeof navigator.clipboard])).toEqual([false, "undefined"]);
    await expect(page.getByRole("link", { name: app.address! })).toHaveAttribute("href", app.address!);
    await page.getByRole("button", { name: "Copier l’adresse" }).press("Enter");
    expect(await colle(page)).toBe(app.address);
    await page.getByRole("button", { name: "Afficher l’accès" }).press("Enter");
    await expect(page.getByRole("heading", { name: "Tout est prêt" })).toBeHidden();
    await expect(page.getByRole("button", { name: "Copier l’identifiant" })).toBeFocused();
    await sansDebordement(page);
    for (const [label, valeur] of [["Copier l’identifiant", "exemple"], ["Copier le mot de passe", "acces-fictif"]]) {
      await page.getByRole("button", { name: label }).press("Enter");
      expect(await colle(page)).toBe(valeur);
    }
    expect(lectures).toEqual(["{}"]);
    expect(erreurs()).toEqual([]);
  } finally {
    await contexte.close();
    relais.fermer();
  }
});

for (const version of ["43", "44", "45"]) {
  test(`Fedora ${version} réunit langue, clés SSH, disque, partitions et application`, async ({ page, serveur }) => {
    const { id } = await preparer(serveur);
    const api = `/admin/api/devices/${id}`;
    const image = `fedora-${version}`;
    const disque = "/dev/sda";
    const cles = "ssh-ed25519 AAAA\nssh-rsa BBBB";
    await modifierReponse<OptionsInstallation>(page, `${api}/install-options`, (options) => ({
      ...options,
      applications: catalogue,
      linux: {
        images: [{ id: image, family: "fedora", version, applications_unavailable: null, supports_ansible: true }],
        models: [],
        regional: { locales: [{ value: "fr_FR.UTF-8", label: "Français (France)" }], keymaps: [] },
        ansible_ready: true,
      },
    }));
    const verifications = await jouer(page, "POST", `${api}/partition-review`, {
      fingerprint: "verification-fedora", version, series: "fedora", architecture: "amd64",
      hostname: "srv-demo", account: "admin", partitions: ["/boot/efi · EFI", "/ · XFS"],
      targets: [{ path: disque, serial: "DEMO-02", size_mb: 256000 }],
      preserved: ["/dev/nvme0n1"], bootloader: disque, erase: [], network: ["Automatique (DHCP)"],
      network_notes: [], password_required: true, root_password_required: false, playbook: null, ansible_source: null,
    });
    const demandes = await jouer(page, "POST", `${api}/install/partition`, { action_id: "99" });
    await page.setViewportSize({ width: 390, height: 844 });
    await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
    await page.getByRole("button", { name: new RegExp(`^Fedora Server ${version}`) }).click();
    await page.getByRole("button", { name: "Partitionner à la main" }).click();
    await page.getByRole("button", { name: "Repartir d’un exemple" }).click();
    await page.getByRole("menuitem", { name: "Un disque, partitions simples" }).click();
    await page.getByRole("button", { name: /^Régler le disque/ }).click();
    await page.getByRole("dialog").getByRole("combobox", { name: "Disque", exact: true }).click();
    await page.getByRole("option", { name: /\/dev\/sda/ }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Appliquer" }).click();
    await page.getByRole("button", { name: "Continuer" }).click();

    await page.getByLabel("Nom de l’appareil").fill("srv-demo");
    for (const libelle of ["Mot de passe", "Le même mot de passe"]) await saisirSecret(page, libelle, "phrase-de-demo");
    await page.getByRole("button", { name: "Réglages régionaux" }).click();
    await page.getByRole("combobox", { name: "Langue", exact: true }).click();
    await page.getByRole("option", { name: "Français (France)", exact: true }).click();
    await page.getByLabel("Clés SSH publiques").fill(cles);
    await page.getByRole("button", { name: "Continuer" }).click();

    await expect(page.getByRole("heading", { name: "Applications", exact: true })).toBeFocused();
    await page.getByRole("checkbox", { name: "Nextcloud" }).check();
    await page.getByLabel("Adresse de l’application", { exact: true }).fill("fichiers.exemple.test");
    await page.getByLabel("Identifiant de connexion").fill("exemple");
    await page.getByLabel("Nom de la première personne").fill("Compte exemple");
    await page.getByLabel("Adresse e-mail de la première personne").fill("exemple@exemple.test");
    await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
    await expect(page.getByRole("heading", { name: `Installer Fedora Server ${version} ?` })).toBeVisible();
    await expect(page.getByRole("definition").filter({ hasText: /^Nextcloud$/ })).toBeVisible();
    await expect(page.getByRole("definition").filter({ hasText: /^Français \(France\)$/ })).toBeVisible();
    const lancer = page.getByRole("button", { name: "Effacer et installer" });
    await expect(lancer).toBeDisabled();
    await page.getByRole("checkbox", { name: /contenu de \/dev\/sda sera perdu/ }).check();
    await lancer.click();
    await expect(page).toHaveURL(new RegExp(`#/appareils/${id}$`));

    const revue = JSON.parse(verifications[0]!);
    const confirmation = JSON.parse(demandes[0]!);
    expect(revue).toMatchObject({
      system: "fedora", image, locale: "fr_FR.UTF-8", admin_user_pubkeys: cles,
      applications: [{ application: "nextcloud", settings: { hostname: "fichiers.exemple.test" } }],
    });
    expect(revue).not.toHaveProperty("password");
    expect(JSON.parse(revue.partition_recipe)).toMatchObject({
      target_disks: [disque],
      disks: [{ path: disque, partitions: expect.arrayContaining([expect.objectContaining({ fs: "xfs", mount: "/" })]) }],
    });
    expect(confirmation).toMatchObject({ ...revue, review: "verification-fedora", confirm: true, password: "phrase-de-demo" });
  });
}
