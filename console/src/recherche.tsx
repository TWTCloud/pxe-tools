import { source } from "@donnees";
import { CommandPalette } from "@cloudflare/kumo";
import {
  ClockCounterClockwiseIcon, DesktopTowerIcon, StackIcon, DownloadSimpleIcon, GearSixIcon, HouseIcon, ListChecksIcon, PlusIcon, type Icon,
} from "@phosphor-icons/react";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { useLecture } from "./api/lecture.ts";
import type { AppareilResume, Famille, SystemeResume } from "./api/types.ts";
import { ETATS, LogoFamille, Touche, iconeAppareil, nomAppareil } from "./composants.tsx";
import { SECTIONS } from "./pages/sections.ts";
import { aller } from "./route.ts";
import { FAMILLES, famille } from "./systemes.ts";

/* Ouverte depuis le menu latéral, la barre du haut, l’accueil ou ⌘K. */
let ouverte = false;
const abonnes = new Set<() => void>();
// Le champ de la palette prend le focus avant que Base UI ne note d’où l’on venait : noté ici à l’ouverture.
const retour: { current: HTMLElement | null } = { current: null };
const definir = (valeur: boolean) => {
  if (valeur && !ouverte) retour.current = document.activeElement as HTMLElement | null;
  ouverte = valeur;
  abonnes.forEach((prevenir) => prevenir());
};
const abonner = (prevenir: () => void) => {
  abonnes.add(prevenir);
  return () => abonnes.delete(prevenir);
};
export const ouvrirRecherche = () => definir(true);

interface Resultat {
  id: string;
  titre: string;
  precision?: string;
  mots: string;
  vers: string;
  icone?: Icon;
  systeme?: Famille;
}

interface Groupe {
  id: string;
  titre: string;
  items: Resultat[];
}

const simplifier = (texte: string) => texte.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replaceAll("’", "'");

function groupesDe(appareils: AppareilResume[], systemes: SystemeResume[] | null): Groupe[] {
  const presents = new Set(systemes?.map((s) => s.family));
  return [
    {
      id: "actions",
      titre: "Actions",
      items: [
        { id: "installer", titre: "Installer un système sur un appareil", mots: "deployer nouveau", vers: "/installer", icone: DownloadSimpleIcon },
        { id: "ajouter", titre: "Ajouter un appareil", mots: "declarer mac nouveau", vers: "/appareils?ajouter=1", icone: PlusIcon },
        { id: "catalogue", titre: "Télécharger un système", mots: "image iso catalogue ajouter", vers: "/systemes/catalogue", icone: StackIcon },
      ],
    },
    {
      id: "appareils",
      titre: "Appareils",
      items: appareils.map((a) => ({
        id: `a-${a.id}`, titre: nomAppareil(a), precision: ETATS[a.display_state].libelle, mots: `${a.mac} ${a.ip ?? ""} ${a.vendor} ${a.model} ${a.serial}`,
        vers: `/appareils/${a.id}`, icone: iconeAppareil(a),
      })),
    },
    {
      id: "systemes",
      titre: "Systèmes",
      // Sans la liste du serveur, on ne sait pas ce qui reste à télécharger : le groupe est omis.
      items: systemes
        ? [
            ...systemes.map((s) => ({ id: `i-${s.id}`, titre: `${famille(s.family).nom} ${s.version}`, precision: "Sur ce serveur", mots: famille(s.family).editeur, vers: "/systemes", systeme: s.family })),
            ...FAMILLES.filter((f) => !presents.has(f.id)).map((f) => ({ id: `f-${f.id}`, titre: f.nom, precision: "À télécharger", mots: f.editeur, vers: "/systemes/catalogue", systeme: f.id })),
          ]
        : [],
    },
    {
      id: "pages",
      titre: "Pages",
      items: [
        { id: "p-accueil", titre: "Accueil", mots: "", vers: "/", icone: HouseIcon },
        { id: "p-appareils", titre: "Appareils", mots: "inventaire machines", vers: "/appareils", icone: DesktopTowerIcon },
        { id: "p-activite", titre: "Activité", mots: "historique journal taches", vers: "/activite", icone: ClockCounterClockwiseIcon },
        { id: "p-modeles", titre: "Modèles d’installation", mots: "preset", vers: "/systemes/modeles", icone: ListChecksIcon },
      ],
    },
    {
      id: "reglages",
      titre: "Réglages",
      items: SECTIONS.map((s) => ({ id: `r-${s.id}`, titre: s.titre, mots: s.mots, vers: `/reglages/${s.id}`, icone: GearSixIcon })),
    },
  ];
}

/** Sans saisie, la liste reste courte ; dès qu’on tape, tout ce qui contient chaque mot. */
function filtrer(tous: Groupe[], texte: string): Groupe[] {
  const cherche = simplifier(texte.trim());
  const limites: Record<string, number> = { reglages: 3, appareils: 4, systemes: 0 };
  return tous
    .map((g) => ({
      ...g,
      items: cherche
        ? g.items.filter((i) => cherche.split(/\s+/).every((mot) => simplifier(`${i.titre} ${i.mots} ${g.titre}`).includes(mot)))
        : g.items.slice(0, limites[g.id]),
    }))
    .filter((g) => g.items.length > 0);
}

export function RechercheRapide() {
  const rechercheOuverte = useSyncExternalStore(abonner, () => ouverte);
  const appareils = useLecture(rechercheOuverte ? source.appareils : null).donnees;
  const systemes = useLecture(rechercheOuverte ? source.systemes : null).donnees;
  const [texte, setTexte] = useState("");

  // Le raccourci vaut partout dans la page, hors de tout composant.
  useEffect(() => {
    const surTouche = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        definir(!ouverte);
      }
    };
    window.addEventListener("keydown", surTouche);
    return () => window.removeEventListener("keydown", surTouche);
  }, []);

  const groupes = useMemo(() => filtrer(groupesDe(appareils ?? [], systemes ?? null), texte), [texte, appareils, systemes]);

  const fermer = () => {
    definir(false);
    setTexte("");
  };
  const choisir = (r: Resultat) => {
    fermer();
    aller(r.vers);
  };

  return (
    <CommandPalette.Root
      open={rechercheOuverte}
      finalFocus={retour}
      onOpenChange={(o) => (o ? definir(true) : fermer())}
      items={groupes}
      value={texte}
      onValueChange={setTexte}
      itemToStringValue={(g: Groupe) => g.titre}
      onSelect={(r: Resultat) => choisir(r)}
      getSelectableItems={(gs: Groupe[]) => gs.flatMap((g) => g.items)}
    >
      <CommandPalette.Input placeholder="Nom, adresse IP, adresse MAC, système, réglage…" aria-label="Recherche rapide" />
      <CommandPalette.List>
        <CommandPalette.Results>
          {(g: Groupe) => (
            <CommandPalette.Group key={g.id} items={g.items}>
              <CommandPalette.GroupLabel>{g.titre}</CommandPalette.GroupLabel>
              <CommandPalette.Items>
                {(r: Resultat) => (
                  <CommandPalette.Item key={r.id} value={r} onClick={() => choisir(r)}>
                    <span className="flex w-full items-center gap-3">
                      {r.systeme ? <LogoFamille id={r.systeme} taille={16} /> : r.icone ? <r.icone size={16} className="shrink-0 text-kumo-subtle" /> : null}
                      <span className="min-w-0 flex-1 truncate">{r.titre}</span>
                      {r.precision && <span className="shrink-0 text-sm text-kumo-subtle">{r.precision}</span>}
                    </span>
                  </CommandPalette.Item>
                )}
              </CommandPalette.Items>
            </CommandPalette.Group>
          )}
        </CommandPalette.Results>
        <CommandPalette.Empty>Aucun résultat pour « {texte} »</CommandPalette.Empty>
      </CommandPalette.List>
      <CommandPalette.Footer>
        <span className="flex items-center gap-2">
          <Touche>↑↓</Touche> Parcourir
        </span>
        <span className="flex items-center gap-2">
          <Touche>↵</Touche> Ouvrir
        </span>
      </CommandPalette.Footer>
    </CommandPalette.Root>
  );
}
