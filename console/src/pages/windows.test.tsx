import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import detail from "../../contract/device.json";
import contrat from "../../contract/windows-assignment.json";
import type { AffectationWindows, FicheAppareil } from "../api/types.ts";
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
