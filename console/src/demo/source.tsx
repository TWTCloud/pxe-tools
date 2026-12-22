/** La source de la démonstration (`VITE_DEMO=1`) : les données de la maquette, sans aucun appel réseau. */
import { DropdownMenu, Tooltip } from "@cloudflare/kumo";
import { FlaskIcon } from "@phosphor-icons/react";
import { useSyncExternalStore } from "react";
import { invalider } from "../api/signal.ts";
import type { Source } from "../api/source.ts";
import { annoncer } from "../messages.ts";
import { aller, analyser } from "../route.ts";
import { APPAREILS, MOI, SYSTEMES, notifications } from "./donnees.ts";

type Parc = "exemple" | "vide";

const PARCS: { valeur: Parc; libelle: string }[] = [
  { valeur: "exemple", libelle: "Parc d’exemple" },
  { valeur: "vide", libelle: "Aucun appareil" },
];

let etat: { parc: Parc; traitementArrete: boolean } = { parc: "exemple", traitementArrete: false };
let lues = ["n3"];
const abonnes = new Set<() => void>();

function modifier(changement: Partial<typeof etat>) {
  etat = { ...etat, ...changement };
  abonnes.forEach((prevenir) => prevenir());
  invalider();
}

const abonner = (prevenir: () => void) => {
  abonnes.add(prevenir);
  return () => abonnes.delete(prevenir);
};

/** `?parc=vide` et `?service=arrete` dans l’adresse choisissent la situation montrée. */
function suivreAdresse() {
  const { parametres } = analyser(window.location.hash);
  const parc = parametres.get("parc");
  if ((parc === "vide" || parc === "exemple") && parc !== etat.parc) {
    lues = ["n3"];
    modifier({ parc });
  }
  if (parametres.get("service") === "arrete" && !etat.traitementArrete) modifier({ traitementArrete: true });
}

function Commandes() {
  const { parc, traitementArrete } = useSyncExternalStore(abonner, () => etat);
  return (
    <div className="ml-auto">
      <DropdownMenu>
        <Tooltip
          content="Cette commande n’existe que dans la maquette"
          render={
            <DropdownMenu.Trigger
              render={
                <button type="button" className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-dashed border-kumo-line px-2 text-xs text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
                  <FlaskIcon size={13} />
                  Maquette : {PARCS.find((p) => p.valeur === parc)?.libelle.toLowerCase()}
                </button>
              }
            />
          }
        />
        <DropdownMenu.Content className="min-w-64">
          <DropdownMenu.Group>
            <DropdownMenu.Label>Situation à montrer</DropdownMenu.Label>
            {PARCS.map((p) => (
              <DropdownMenu.Item key={p.valeur} selected={parc === p.valeur} onClick={() => { modifier({ parc: p.valeur }); aller("/"); }}>
                {p.libelle}
              </DropdownMenu.Item>
            ))}
          </DropdownMenu.Group>
          <DropdownMenu.Separator />
          <DropdownMenu.CheckboxItem checked={traitementArrete} onCheckedChange={(v) => modifier({ traitementArrete: v })}>
            Service de traitement arrêté
          </DropdownMenu.CheckboxItem>
        </DropdownMenu.Content>
      </DropdownMenu>
    </div>
  );
}

export const source: Source = {
  moi: async () => MOI,
  notifications: async () => (etat.parc === "vide" ? [] : notifications()),
  lues: {
    lire: () => lues,
    marquer(cles) {
      lues = [...new Set([...lues, ...cles])];
    },
  },
  appareils: async () => (etat.parc === "vide" ? [] : APPAREILS),
  systemes: async () => (etat.parc === "vide" ? SYSTEMES.slice(0, 1) : SYSTEMES),
  deconnecter: () => annoncer("Maquette", "La déconnexion n’est pas simulée.", "info"),
  demarrer() {
    suivreAdresse();
    window.addEventListener("hashchange", suivreAdresse);
  },
  Commandes,
};
