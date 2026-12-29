import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import detail from "../../contract/device.json";
import contrat from "../../contract/windows-assignment.json";
import type { AffectationWindows, FicheAppareil, Moi } from "../api/types.ts";
import { VueFiche } from "./fiche.tsx";
import { BanniereWindows } from "./windows.tsx";

const FICHE = detail as FicheAppareil;
const DEPART = (contrat as AffectationWindows).assignment!;
const MIDI = Date.parse("2026-12-22T12:00:00Z");
const rendre = (changement: Partial<typeof DEPART>) => renderToStaticMarkup(<BanniereWindows a={FICHE} affectation={{ ...DEPART, expires_at: "2026-12-22T12:30:00Z", ...changement }} maintenant={MIDI} />);

test("une_installation_de_windows_se_retire_tant_que_l_appareil_ne_l_a_pas_demarree", () => {
  const attendue = rendre({});
  expect(attendue).toContain("sera installé au prochain démarrage");
  expect(attendue).toContain("Retirer");
  for (const etape of [{ served: true }, { served: true, applied: true }, { served: true, applied: true, first_boot: true }]) expect(rendre(etape)).not.toContain("Retirer");
});

test("une_installation_de_windows_non_demarree_dans_l_heure_le_dit", () => {
  const hier = "2026-12-21T12:00:00Z";
  expect(rendre({ expires_at: hier })).toContain("n’a pas démarré par le réseau dans l’heure");
  expect(rendre({ expires_at: hier, served: true })).toContain("la copie n’a pas été confirmée");
  // Le délai ne vaut que jusqu’à la copie.
  expect(rendre({ expires_at: hier, served: true, applied: true })).not.toContain("à temps");
  expect(rendre({ expires_at: null })).toContain("Démarrez l’appareil par le réseau. ");
});

test("windows_demarre_se_dit_meme_si_la_fiche_garde_l_ancien_systeme", () => {
  const moi: Moi = { id: 1, username: "exemple", admin: false, permissions: ["devices.read", "devices.write"], sections: ["devices"], version: null, source: "https://example.test/source", sign_in: { external: false } };
  const affectation = { ...DEPART, served: true, applied: true, first_boot: true };
  const fiche = (system: FicheAppareil["system"]) => renderToStaticMarkup(
    <VueFiche moi={moi} fiche={{ ...FICHE, pending_request: null, presence: null, display_state: "installe", system }} historique={undefined} windows={affectation} onglet="" />);
  const demarre = `${affectation.label} a démarré sur cet appareil`;

  const debian = fiche({ family: "debian", version: "13.7.0", installed_at: null });
  expect(debian).toContain(demarre);
  expect(debian).toContain("La fiche affiche encore l’ancien système, Debian 13.7.0.");
  // L’appareil est déjà noté installé : le demander une seconde fois ne changerait rien.
  expect(debian).not.toContain("Corriger son état");

  for (const system of [null, { family: "windows", version: null, installed_at: null } as const]) expect(fiche(system)).not.toContain(demarre);
});
