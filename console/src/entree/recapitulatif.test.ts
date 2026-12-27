import { expect, test, vi } from "vitest";
import { optionsChoisies, parLeReseau } from "./recapitulatif.ts";
import { creerDossier, type Configuration } from "./serveur.ts";

const VIDE: Configuration = {
  user: "atelier", interfaces: [], network: null, alpine_ready: false, revision: null,
  options: { directory: "", inbox: "/srv/http/media/inbox", git: null, ansible: false, ansible_available: false },
};

test("le_bouton_replie_dit_ce_qui_a_change", () => {
  expect(optionsChoisies(VIDE)).toBe("");
  expect(optionsChoisies({ ...VIDE, options: { ...VIDE.options, directory: "/mnt/iso", ansible: true, git: { repository: "git@git.example.test:a/b.git", branch: "main", profile: "" } } })).toBe("dossier des ISO, Ansible, modèles depuis Git");
});

test("decouvrir_la_console_n_est_pas_installer_par_le_reseau", () => {
  expect(parLeReseau(VIDE)).toBe(false);
  expect(parLeReseau({ ...VIDE, network: { role: "console" } })).toBe(false);
  expect(parLeReseau({ ...VIDE, network: { role: "proxy" } })).toBe(true);
});

test("un_dossier_cree_se_suit_jusqu_au_resultat", async () => {
  const repondre = (...reponses: Response[]) => vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(reponses.shift())));
  const cree = () => Response.json({ id: 7, path: "/mnt/iso" }, { status: 202 });
  repondre(cree(), Response.json({ status: "pending", message: null }), Response.json({ status: "success", message: "" }));
  await expect(creerDossier("/mnt", "iso", 0)).resolves.toBe("/mnt/iso");
  repondre(cree(), Response.json({ status: "failed", message: "Un dossier ou un fichier porte déjà ce nom." }));
  await expect(creerDossier("/mnt", "iso", 0)).rejects.toThrow("porte déjà ce nom");
  repondre(Response.json({ error: "La création est indisponible ici." }, { status: 422 }));
  await expect(creerDossier("/mnt", "iso", 0)).rejects.toThrow("La création est indisponible ici.");
  vi.unstubAllGlobals();
});
