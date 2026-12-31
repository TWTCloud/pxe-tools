// SPDX-License-Identifier: AGPL-3.0-only
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./outils/essai.ts";
import { ouvrir } from "./outils/controles.ts";

const preparation = "bootstrap:prepare_alpine_service";
const retrait = "bootstrap:remove_alpine_service";
const entretien = (page: Page) => page.getByRole("complementary", { name: "Entretien des systèmes" });

test("en console seule, Alpine peut être préparée puis relancée après un échec", async ({ page, serveur }) => {
  serveur.base((b) => b.exec("UPDATE settings SET value='off' WHERE key='pxe_enabled'"));
  try {
    await ouvrir(page, "/systemes", "Systèmes");
    const bloc = entretien(page);
    await bloc.getByRole("button", { name: "Préparer maintenant" }).click();
    await expect(bloc.getByText("En attente", { exact: true })).toBeVisible();
    const derniere = (statut: string, progression: number, message: string) => serveur.base((b) => b.prepare(
      "UPDATE init_jobs SET status=?,progress_percent=?,message=? WHERE id=(SELECT MAX(id) FROM init_jobs WHERE job_type=?)",
    ).run(statut, progression, message, preparation));
    derniere("running", 42, "Téléchargement d’Alpine");
    await expect(bloc.getByRole("meter", { name: "Préparation d’Alpine" })).toHaveAttribute("aria-valuenow", "42");
    derniere("failed", 42, "Le réseau a coupé.");
    await expect(bloc.getByText("Le réseau a coupé.")).toBeVisible();
    await bloc.getByRole("button", { name: "Relancer la préparation" }).click();
    await expect(bloc.getByText("En attente", { exact: true })).toBeVisible();
    const demandes = serveur.base((b) => b.prepare("SELECT status FROM init_jobs WHERE job_type=? ORDER BY id").all(preparation));
    expect(demandes).toEqual([{ status: "failed" }, { status: "pending" }]);
  } finally {
    serveur.base((b) => {
      b.prepare("DELETE FROM init_jobs WHERE job_type=?").run(preparation);
      b.exec("UPDATE settings SET value='on' WHERE key='pxe_enabled'");
    });
  }
});

test("le réseau PXE retient Alpine, dont le retrait exige ensuite son nom", async ({ page, serveur, surveillance }) => {
  const ancien = join(serveur.racineHttp, "netboot/alpine-service/3.19.7");
  mkdirSync(ancien, { recursive: true });
  writeFileSync(join(ancien, "temoin"), "image précédente de recette");
  try {
    await ouvrir(page, "/systemes", "Systèmes");
    const bloc = entretien(page);
    await expect(bloc.getByText(/Le serveur PXE a besoin d’Alpine/)).toBeVisible();
    await expect(bloc.getByRole("button", { name: "Retirer Alpine…" })).toHaveCount(0);

    serveur.base((b) => b.exec("UPDATE settings SET value='off' WHERE key='pxe_enabled'"));
    await page.reload();
    await bloc.getByRole("button", { name: "Retirer Alpine…" }).click();
    const fenetre = page.getByRole("alertdialog", { name: "Retirer Alpine ?" });
    const confirmer = fenetre.getByRole("button", { name: "Retirer Alpine", exact: true });
    const champ = fenetre.getByLabel("Saisissez Alpine pour confirmer");
    await expect(confirmer).toBeDisabled();
    await champ.fill("alpine");
    await expect(confirmer).toBeDisabled();
    await champ.fill("Alpine");

    surveillance.tolerer(/status of 409/);
    serveur.base((b) => b.exec("UPDATE settings SET value='on' WHERE key='pxe_enabled'"));
    await confirmer.click();
    await expect(fenetre.getByRole("alert")).toContainText("Le serveur PXE a besoin d’Alpine");
    await expect(confirmer).toBeDisabled();

    serveur.base((b) => b.exec("UPDATE settings SET value='off' WHERE key='pxe_enabled'"));
    await page.reload();
    await bloc.getByRole("button", { name: "Retirer Alpine…" }).click();
    await champ.fill("Alpine");
    await confirmer.click();
    await expect(bloc.getByText("Retrait en cours", { exact: true })).toBeVisible();
    const demande = serveur.base((b) => b.prepare("SELECT status FROM init_jobs WHERE job_type=?").get(retrait));
    expect(demande).toEqual({ status: "pending" });
  } finally {
    serveur.base((b) => {
      b.prepare("DELETE FROM init_jobs WHERE job_type=?").run(retrait);
      b.exec("UPDATE settings SET value='on' WHERE key='pxe_enabled'");
    });
    rmSync(ancien, { recursive: true });
  }
});
