import { source } from "@donnees";
import { CommandPalette } from "@cloudflare/kumo";
import {
  ClockCounterClockwiseIcon, DesktopTowerIcon, StackIcon, DownloadSimpleIcon, GearSixIcon, HouseIcon, ListChecksIcon, PlusIcon, SquaresFourIcon, type Icon,
} from "@phosphor-icons/react";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useLecture } from "./api/lecture.ts";
import { APPAREILS_AU_PLUS } from "./api/source.ts";
import type { AppareilResume, Famille, Moi, SystemeResume } from "./api/types.ts";
import { ETATS, LogoFamille, Touche, iconeAppareil, nomAppareil } from "./composants.tsx";
import { peut, useMoi, voit } from "./droits.ts";
import { sectionsPermises } from "./pages/sections.ts";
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
  /** Numéro d’un appareil : saisi tel quel, il le désigne avant tout autre résultat. */
  numero?: number;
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

/** La palette ne propose que ce que le compte peut ouvrir ou faire. */
export function groupesDe(moi: Moi | undefined, appareils: AppareilResume[], systemes: SystemeResume[] | null): Groupe[] {
  const presents = new Set(systemes?.map((s) => s.family));
  const si = (condition: boolean, resultat: Resultat) => (condition ? [resultat] : []);
  return [
    {
      id: "actions",
      titre: "Actions",
      items: [
        ...si(peut(moi, "deployments.write"), { id: "installer", titre: "Installer un système sur un appareil", mots: "deployer nouveau", vers: "/installer", icone: DownloadSimpleIcon }),
        ...si(peut(moi, "devices.write"), { id: "ajouter", titre: "Ajouter un appareil", mots: "declarer mac nouveau", vers: "/appareils?ajouter=1", icone: PlusIcon }),
        ...si(peut(moi, "images.write"), { id: "catalogue", titre: "Télécharger un système", mots: "image iso catalogue ajouter", vers: "/systemes/catalogue", icone: StackIcon }),
      ],
    },
    {
      id: "appareils",
      titre: "Appareils",
      items: (voit(moi, "devices") ? appareils : []).map((a) => ({
        id: `a-${a.id}`, titre: nomAppareil(a), numero: a.number, precision: `#${a.number} · ${ETATS[a.display_state].libelle}`, mots: `${a.mac} ${a.ip ?? ""} ${a.vendor} ${a.model} ${a.serial}`,
        vers: `/appareils/${a.id}`, icone: iconeAppareil(a),
      })),
    },
    {
      id: "systemes",
      titre: "Systèmes",
      // Sans la liste du serveur, on ne sait pas ce qui reste à télécharger : le groupe est omis.
      items: systemes && voit(moi, "images")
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
        ...si(voit(moi, "overview"), { id: "p-accueil", titre: "Accueil", mots: "", vers: "/", icone: HouseIcon }),
        ...si(voit(moi, "devices"), { id: "p-appareils", titre: "Appareils", mots: "inventaire machines", vers: "/appareils", icone: DesktopTowerIcon }),
        ...si(peut(moi, "applications.read"), { id: "p-applications", titre: "Applications", mots: "mises a jour versions", vers: "/applications", icone: SquaresFourIcon }),
        ...si(voit(moi, "activity", "jobs"), { id: "p-activite", titre: "Activité", mots: "historique journal taches", vers: "/activite", icone: ClockCounterClockwiseIcon }),
        ...si(voit(moi, "presets"), { id: "p-modeles", titre: "Modèles d’installation", mots: "preset", vers: "/systemes/modeles", icone: ListChecksIcon }),
      ],
    },
    {
      id: "reglages",
      titre: "Réglages",
      items: sectionsPermises(moi).map((s) => ({ id: `r-${s.id}`, titre: s.titre, mots: s.mots, vers: `/reglages/${s.id}`, icone: GearSixIcon })),
    },
  ];
}

/**
 * Sans saisie, la liste reste courte ; dès qu’on tape, tout ce qui contient chaque mot.
 * `#42` ne retient que l’appareil 42 ; `42` le place en tête, avant les adresses et numéros de série.
 */
export function filtrer(tous: Groupe[], texte: string): Groupe[] {
  const cherche = simplifier(texte.trim());
  const [, diese, chiffres] = /^(#?)(\d+)$/.exec(cherche) ?? [];
  const porte = (i: Resultat) => i.numero === Number(chiffres);
  const limites: Record<string, number> = { reglages: 3, appareils: 4, systemes: 0 };
  return tous
    .map((g) => ({
      ...g,
      items: cherche
        ? g.items
            .filter((i) => porte(i) || (!diese && cherche.split(/\s+/).every((mot) => simplifier(`${i.titre} ${i.mots} ${g.titre}`).includes(mot))))
            .sort((a, b) => Number(porte(b)) - Number(porte(a)))
        : g.items.slice(0, limites[g.id]),
    }))
    .filter((g) => g.items.length > 0);
}

export function RechercheRapide() {
  const rechercheOuverte = useSyncExternalStore(abonner, () => ouverte);
  const moi = useMoi();
  const lisible = rechercheOuverte && peut(moi, "devices.read");
  const debutDuParc = useLecture(lisible ? source.appareils : null).donnees;
  const systemes = useLecture(rechercheOuverte && peut(moi, "images.read") ? source.systemes : null).donnees;
  const [texte, setTexte] = useState("");
  // Au-delà de ce que le serveur rend d’un coup, c’est lui qui cherche, un court instant après la frappe.
  const [cherche, setCherche] = useState("");
  const minuteur = useRef<number>(undefined);
  const parcCoupe = debutDuParc?.length === APPAREILS_AU_PLUS;
  const lireCherche = useMemo(() => (lisible && parcCoupe && cherche ? () => source.appareils(cherche) : null), [lisible, parcCoupe, cherche]);
  const trouves = useLecture(lireCherche).donnees;
  const appareils = lireCherche ? (trouves ?? debutDuParc) : debutDuParc;

  const saisir = (saisie: string) => {
    setTexte(saisie);
    window.clearTimeout(minuteur.current);
    // Le serveur cherche la saisie d’un bloc : on lui donne le mot le plus long, le reste est filtré ici.
    const mot = saisie.trim().split(/\s+/).sort((a, b) => b.length - a.length)[0] ?? "";
    minuteur.current = window.setTimeout(() => setCherche(mot), 250);
  };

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

  const groupes = useMemo(() => filtrer(groupesDe(moi, appareils ?? [], systemes ?? null), texte), [moi, texte, appareils, systemes]);

  const fermer = () => {
    definir(false);
    window.clearTimeout(minuteur.current);
    setTexte("");
    setCherche("");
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
      onValueChange={saisir}
      itemToStringValue={(g: Groupe) => g.titre}
      onSelect={(r: Resultat) => choisir(r)}
      getSelectableItems={(gs: Groupe[]) => gs.flatMap((g) => g.items)}
    >
      <CommandPalette.Input placeholder="#42, nom, adresse IP ou MAC, système, réglage…" aria-label="Recherche rapide" />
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
