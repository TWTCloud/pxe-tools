import { CommandPalette } from "@cloudflare/kumo";
import {
  ClockCounterClockwiseIcon, DesktopTowerIcon, StackIcon, DownloadSimpleIcon, GearSixIcon, HouseIcon, ListChecksIcon, PlusIcon, type Icon,
} from "@phosphor-icons/react";
import { useEffect, useMemo, useState } from "react";
import { ETATS, LogoFamille, Touche, iconeAppareil } from "./composants.tsx";
import { FAMILLES, famille, type Famille } from "./donnees.ts";
import { modifier, nomAppareil, nomImage, useMaquette } from "./magasin.ts";
import { SECTIONS } from "./pages/sections.ts";
import { aller } from "./route.ts";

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

export function RechercheRapide() {
  const { rechercheOuverte, appareils, images } = useMaquette();
  const [texte, setTexte] = useState("");

  useEffect(() => {
    const surTouche = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        modifier((etat) => ({ rechercheOuverte: !etat.rechercheOuverte }));
      }
    };
    window.addEventListener("keydown", surTouche);
    return () => window.removeEventListener("keydown", surTouche);
  }, []);

  const groupes = useMemo<Groupe[]>(() => {
    const presents = new Set(images.map((i) => i.famille));
    const tous: Groupe[] = [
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
          id: `a-${a.id}`, titre: nomAppareil(a), precision: ETATS[a.etat].libelle, mots: `${a.mac} ${a.ip ?? ""} ${a.marque} ${a.modele} ${a.serie}`,
          vers: `/appareils/${a.id}`, icone: iconeAppareil(a),
        })),
      },
      {
        id: "systemes",
        titre: "Systèmes",
        items: [
          ...images.map((i) => ({ id: `i-${i.id}`, titre: nomImage(i), precision: "Sur ce serveur", mots: famille(i.famille).editeur, vers: "/systemes", systeme: i.famille })),
          ...FAMILLES.filter((f) => !presents.has(f.id)).map((f) => ({ id: `f-${f.id}`, titre: f.nom, precision: "À télécharger", mots: f.editeur, vers: "/systemes/catalogue", systeme: f.id })),
        ],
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
    const cherche = simplifier(texte.trim());
    if (!cherche) return tous.map((g) => (g.id === "reglages" ? { ...g, items: g.items.slice(0, 3) } : g.id === "appareils" ? { ...g, items: g.items.slice(0, 4) } : g.id === "systemes" ? { ...g, items: [] } : g)).filter((g) => g.items.length > 0);
    return tous
      .map((g) => ({ ...g, items: g.items.filter((i) => cherche.split(/\s+/).every((mot) => simplifier(`${i.titre} ${i.mots} ${g.titre}`).includes(mot))) }))
      .filter((g) => g.items.length > 0);
  }, [texte, appareils, images]);

  const fermer = () => {
    modifier({ rechercheOuverte: false });
    setTexte("");
  };
  const choisir = (r: Resultat) => {
    fermer();
    aller(r.vers);
  };

  return (
    <CommandPalette.Root
      open={rechercheOuverte}
      onOpenChange={(o) => (o ? modifier({ rechercheOuverte: true }) : fermer())}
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
        <CommandPalette.Empty>Aucun résultat pour « {texte} »</CommandPalette.Empty>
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
