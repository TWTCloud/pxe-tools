// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";

test("le choix de l’appareil s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/installer", "Installer un système");
  await expect(page.getByRole("heading", { name: "Quel appareil ?" })).toBeVisible();
  await page.getByRole("button", { name: /^atelier-01/ }).click();
  await expect(page).toHaveURL(/#\/appareils\/1\/installer$/);
});

test("un appareil occupé explique pourquoi il ne s’installe pas", async ({ page }) => {
  await verifierOuverture(page, "/appareils/5/installer", "Installer un système");
  await expect(page.getByRole("heading", { name: "Installation impossible pour le moment" })).toBeVisible();
});

for (const [appareil, viewport] of Object.entries({ "un ordinateur": { width: 1280, height: 800 }, "un téléphone": { width: 390, height: 844 } }))
  test(`Debian s’installe au clavier depuis ${appareil}, de la première étape au suivi`, async ({ page, serveur }) => {
    const { id, nom } = await preparer(serveur);
    await page.setViewportSize(viewport);
    await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
    const etape = async (titre: string) => {
      // À chaque étape, le focus revient au titre pour le clavier et le lecteur d’écran.
      await expect(page.getByRole("heading", { name: titre })).toBeFocused();
      await sansDebordement(page);
    };
    await etape("Quel système installer ?");
    await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).press("Enter");
    await etape("Sur quel disque ?");
    await page.getByRole("button", { name: /nvme0n1/ }).press("Enter");
    await etape("Comment s’appellera-t-il ?");

    await page.getByRole("combobox", { name: "Modèle d’installation" }).press("Enter");
    await page.getByRole("option", { name: /^Debian 13 · Standard/ }).press("Enter");
    const champ = page.getByLabel("Nom de l’appareil");
    await champ.fill("nom_refusé");
    await champ.press("Enter");
    await expect(champ).toHaveAttribute("aria-invalid", "true");
    await expect(champ).toBeFocused();
    await champ.fill(nom);
    await champ.press("Enter");

    await etape("Installer Debian 13.7.0 ?");
    const lancer = page.getByRole("button", { name: "Effacer le disque et installer" });
    await expect(lancer).toBeDisabled();
    await page.getByRole("checkbox", { name: /^J’ai compris que/ }).press("Space");
    await lancer.press("Enter");
    await expect(page).toHaveURL(new RegExp(`#/appareils/${id}/suivi$`));
    await expect(page.getByRole("heading", { name: `Démarrez ${nom} pour commencer` })).toBeVisible();
    expect(serveur.base((b) => b.prepare("SELECT type, status FROM actions WHERE machine_id=?").get(id))).toMatchObject({ type: "install_only", status: "pending" });
  });

test("un long nom de modèle tient à 320 px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/1/installer", "Installer un système");
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await expect(page.getByRole("combobox", { name: "Modèle d’installation" })).toHaveText(/prévu pour/);
  await sansDebordement(page);
});

test("un refus du serveur rend le réglage Debian à corriger visible", async ({ page, serveur, surveillance }) => {
  const { id } = await preparer(serveur);
  surveillance.tolerer(new RegExp(`status of 422.*/admin/api/devices/${id}/install/debian`));
  await page.setViewportSize({ width: 390, height: 844 });
  await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await page.getByRole("combobox", { name: "Modèle d’installation" }).click();
  await page.getByRole("option", { name: /^Debian 13 · Standard/ }).click();

  const compte = page.getByRole("button", { name: "Compte administrateur et réglages de cette installation" });
  const fins = page.getByRole("button", { name: "Réglages fins de Debian" });
  if (await compte.getAttribute("aria-expanded") === "false") await compte.click();
  await fins.click();
  const repertoire = page.getByRole("textbox", { name: "Répertoire du miroir" });
  await repertoire.fill("debian");

  const refuser = async () => {
    await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
    await page.getByRole("checkbox", { name: /^J’ai compris que/ }).check();
    const [reponse] = await Promise.all([
      page.waitForResponse((r) => r.url().endsWith(`/admin/api/devices/${id}/install/debian`) && r.request().method() === "POST"),
      page.getByRole("button", { name: "Effacer le disque et installer" }).click(),
    ]);
    expect(reponse.status()).toBe(422);
    return reponse.json();
  };

  const message = "Vérifiez le réglage « Répertoire du miroir ».";
  expect(await refuser()).toMatchObject({ error: "invalid_request", field: "opt_directory", message });
  await expect(compte).toHaveAttribute("aria-expanded", "true");
  await expect(fins).toHaveAttribute("aria-expanded", "true");
  await expect(repertoire).toBeFocused();
  await expect(repertoire).toBeInViewport();
  await expect(repertoire).toHaveAttribute("aria-invalid", "true");
  await expect(repertoire).toHaveAccessibleDescription(message);
  await expect(repertoire).toHaveValue("debian");
  await expect(page.getByText("Rien n’a été programmé")).not.toBeVisible();

  await repertoire.fill("");
  await expect(repertoire).toBeFocused();
  await expect(repertoire).not.toHaveAttribute("aria-invalid", "true");
  await page.getByRole("textbox", { name: "Fuseau horaire" }).fill("invalide");
  const global = await refuser();
  expect(global).not.toHaveProperty("field");
  await expect(page.getByText("Rien n’a été programmé")).toBeVisible();
  await expect(page.getByText("Fuseau horaire IANA invalide")).toBeVisible();
  expect(serveur.base((b) => b.prepare("SELECT COUNT(*) AS n FROM actions WHERE machine_id=?").get(id))).toEqual({ n: 0 });
});

test("chaque système proposé montre ses réglages sans rien couper", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  for (const systeme of [/^Ubuntu/, /^Windows Server/]) {
    await page.goto("about:blank");
    await ouvrir(page, "/appareils/1/installer", "Installer un système");
    await page.getByRole("button", { name: systeme }).click();
    const disque = page.getByRole("button", { name: /nvme0n1/ });
    await expect(page.getByRole("heading", { name: /^(Sur quel disque|Quel modèle|Comment)/ })).toBeVisible();
    if (await disque.isVisible()) await disque.click();
    await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
    await sansDebordement(page);
  }
});

test("Kickstart propose les valeurs du modèle et refuse une clé privée", async ({ page, serveur }) => {
  const { id } = await preparer(serveur, { unSeulDisque: true });
  await page.route(`**/admin/api/devices/${id}/install-options`, async (route) => {
    const response = await route.fetch();
    const options = await response.json();
    await route.fulfill({ response, json: {
      ...options,
      linux: {
        ...options.linux,
        images: [{ id: "almalinux-10", family: "almalinux", version: "10", supports_ansible: true }],
        models: [{ id: "10", family: "almalinux", version: "10", name: "Modèle AlmaLinux", account: "admin",
          regional: { locale: "fr_FR.UTF-8", keymap: "fr(latin9)", zone: "Europe/Paris" }, admin_user_pubkeys: "ssh-ed25519 AAAA" }],
        ansible_ready: true,
      },
      ansible: { mode: "profile", playbooks: ["serveur"] },
    } });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
  await page.getByRole("button", { name: /^AlmaLinux 10/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  const modele = page.getByRole("combobox", { name: "Modèle d’installation (facultatif)" });
  await modele.click();
  await page.getByRole("option", { name: "Modèle AlmaLinux" }).click();
  const repli = page.getByRole("button", { name: "Réglages régionaux" });
  await expect(repli).toHaveAttribute("aria-expanded", "false");
  await repli.click();
  await expect(page.getByRole("combobox", { name: "Langue", exact: true })).toHaveText("Français (France) (modèle)");
  await expect(page.getByLabel("Fuseau horaire")).toHaveAttribute("placeholder", "Europe/Paris");
  const cles = page.getByLabel("Clés SSH publiques");
  await expect(cles).toHaveAttribute("placeholder", "ssh-ed25519 AAAA");
  await cles.fill("-----BEGIN OPENSSH PRIVATE KEY-----");
  const verifier = page.getByRole("button", { name: "Vérifier avant d’installer" });
  await verifier.click();
  await expect(cles).toHaveAttribute("aria-invalid", "true");
  await cles.fill("ssh-ed25519 AAAA\nssh-rsa BBBB");
  await page.getByRole("button", { name: "Avancé : configuration Ansible" }).click();
  await page.getByText("Choisir le playbook et les variables", { exact: true }).click();
  await page.getByRole("combobox", { name: "Playbook" }).click();
  await page.getByRole("option", { name: "serveur" }).click();
  await sansDebordement(page);
  await verifier.click();
  await expect(page.getByRole("heading", { name: "Installer AlmaLinux 10 ?" })).toBeVisible();
  await expect(page.getByText("serveur", { exact: true })).toBeVisible();
});
