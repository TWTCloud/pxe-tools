/** Schéma d’un appareil : ce qui l’installe → l’appareil → ses disques. */
import { Flow, cn } from "@cloudflare/kumo";
import { ArrowDownIcon, CaretDownIcon, HardDriveIcon, ListChecksIcon, NetworkIcon, StackIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import type { DisqueAppareil, EtatAppareil, FicheAppareil, Moi, SystemeAppareil } from "../api/types.ts";
import { Copiable, ETATS, LogoFamille, iconeAppareil, nomAppareil } from "../composants.tsx";
import { peut } from "../droits.ts";
import { lignesPartitions, memoire, resumeDisque, santeDisque, taille, typeDisque } from "../releve.ts";
import { lien } from "../route.ts";
import { famille } from "../systemes.ts";
import { depuis, quandExact } from "../temps.ts";
import { nomSysteme } from "./appareils.tsx";

export const ARCHITECTURES: Record<string, string> = { amd64: "Intel / AMD 64 bits", arm64: "ARM 64 bits" };

function Noeud({ icone, titre, marque, children, large }: { icone: ReactNode; titre: ReactNode; marque?: ReactNode; children?: ReactNode; large?: boolean }) {
  const [ouvert, setOuvert] = useState(false);
  return (
    <div className={cn("rounded-xl bg-kumo-canvas p-[3px] ring ring-kumo-hairline", large ? "w-full" : "w-[256px] @min-[1040px]:w-[268px]")}>
      <button
        type="button"
        aria-expanded={ouvert}
        onClick={() => setOuvert(!ouvert)}
        className="flex h-11 w-full cursor-pointer items-center gap-2.5 rounded-[9px] bg-kumo-base px-3 text-left text-base ring ring-kumo-line hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"
      >
        <span className="shrink-0 text-kumo-subtle">{icone}</span>
        <span className="min-w-0 flex-1 truncate font-medium text-kumo-default">{titre}</span>
        {marque}
        <CaretDownIcon size={14} className={cn("shrink-0 text-kumo-subtle transition-transform duration-200", ouvert && "rotate-180")} />
      </button>
      {ouvert && <div className="px-3 py-2.5 text-sm text-kumo-subtle">{children}</div>}
    </div>
  );
}

const Paire = ({ nom, children }: { nom: string; children: ReactNode }) => (
  <div className="flex items-baseline gap-2 py-0.5">
    <span className="shrink-0 text-kumo-subtle">{nom}</span>
    <span aria-hidden="true" className="h-px min-w-3 flex-1 self-center bg-kumo-hairline" />
    <span className="text-right text-kumo-default">{children}</span>
  </div>
);

const Etiquette = ({ children, ton }: { children: ReactNode; ton?: "alerte" }) => (
  <span className={cn("shrink-0 rounded-md px-1.5 py-0.5 text-xs", ton === "alerte" ? "bg-kumo-warning-tint text-kumo-warning" : "bg-kumo-tint text-kumo-subtle")}>{children}</span>
);

function NoeudAppareil({ a, large }: { a: FicheAppareil; large?: boolean }) {
  const Icone = iconeAppareil(a);
  const pastille = { success: "bg-kumo-success", error: "bg-kumo-danger", warning: "bg-kumo-warning", neutral: "bg-kumo-contrast" }[ETATS[a.display_state].ton];
  const releve = a.inventory;
  const quantite = (releve && memoire(releve)) ?? (a.display_state === "inventaire" ? "En cours de lecture" : undefined);
  return (
    <div className={cn("rounded-xl bg-kumo-canvas p-[3px] ring ring-kumo-hairline", large ? "w-full" : "w-[248px] @min-[1040px]:w-[284px]")}>
      <div className="overflow-hidden rounded-[9px] bg-kumo-base ring ring-kumo-line">
        <div className="flex h-11 items-center gap-2.5 border-b border-kumo-hairline px-3">
          <Icone size={16} className="shrink-0 text-kumo-default" />
          <span className="min-w-0 flex-1 truncate text-base font-semibold text-kumo-default">{nomAppareil(a)}</span>
          <span role="img" aria-label={ETATS[a.display_state].libelle} title={ETATS[a.display_state].libelle} className={cn("size-2.5 shrink-0 rounded-full", pastille)} />
        </div>
        <div className="px-3 py-2.5 text-sm">
          <Paire nom="État">{ETATS[a.display_state].libelle}</Paire>
          {quantite && <Paire nom="Mémoire">{quantite}</Paire>}
          {releve?.cpu.cores && <Paire nom="Processeur">{releve.cpu.cores} cœurs</Paire>}
          {releve?.firmware.boot_mode && <Paire nom="Démarrage">{releve.firmware.boot_mode}</Paire>}
        </div>
      </div>
    </div>
  );
}

function NoeudReseau({ a, large }: { a: FicheAppareil; large?: boolean }) {
  return (
    <Noeud large={large ?? false} icone={<NetworkIcon size={16} />} titre="Démarrage par le réseau">
      <Paire nom="IP">{a.ip ? <Copiable valeur={a.ip} /> : "Aucune"}</Paire>
      <Paire nom="MAC"><Copiable valeur={a.mac} /></Paire>
      <Paire nom="Dernière fois">{a.last_boot_at ? depuis(a.last_boot_at) : "jamais"}</Paire>
    </Noeud>
  );
}

const ROLES: Partial<Record<EtatAppareil, string>> = { installe: "Installé", programmee: "Prévu", installation: "En cours", echec: "Échec", inconnu: "À vérifier" };
const SANS_CHOIX: EtatAppareil[] = ["pret", "attendu", "inventaire", "aInventorier", "effacement"];

function NoeudSysteme({ a, moi, large }: { a: FicheAppareil; moi: Moi | undefined; large?: boolean }) {
  const aucun = SANS_CHOIX.includes(a.display_state);
  const systeme = aucun ? null : (a.system ?? a.planned_system);
  if (!systeme)
    return (
      <Noeud large={large ?? false} icone={<StackIcon size={16} />} titre={aucun ? "Aucun système choisi" : "Système non indiqué"}>
        <p className="m-0 text-pretty">
          {aucun ? "Choisissez un système : il sera envoyé à l’appareil par le réseau." : "TWT Deploy ne dit pas quel système est sur cet appareil pour le moment. Le contenu des disques en donne une idée."}
        </p>
        {a.display_state === "pret" && peut(moi, "deployments.write") && <a href={lien(`/appareils/${a.id}/installer`)} className="mt-1.5 inline-block text-kumo-link">Choisir un système</a>}
      </Noeud>
    );
  const role = ROLES[a.display_state];
  return (
    <Noeud large={large ?? false} icone={<LogoFamille id={systeme.family} taille={16} />} titre={nomSysteme(systeme)} marque={role && <Etiquette>{role}</Etiquette>}>
      {a.architecture && <Paire nom="Architecture">{ARCHITECTURES[a.architecture] ?? a.architecture}</Paire>}
      {a.display_state === "installe" && systeme.installed_at && <Paire nom="Installé">{quandExact(systeme.installed_at)}</Paire>}
    </Noeud>
  );
}

/** Le modèle du système installé ou prévu. */
const modeleMontre = (a: FicheAppareil, moi: Moi | undefined) => (a.display_state !== "pret" && peut(moi, "presets.read") ? a.preset : null);

function NoeudModele({ a, moi, large }: { a: FicheAppareil; moi: Moi | undefined; large?: boolean }) {
  const modele = modeleMontre(a, moi);
  if (!modele) return null;
  return (
    <Noeud large={large ?? false} icone={<ListChecksIcon size={16} />} titre={modele.name} marque={<Etiquette>Modèle</Etiquette>}>
      {modele.description && <p className="m-0 text-pretty">{modele.description}</p>}
      <a href={lien("/systemes/modeles")} className="mt-1.5 inline-block text-kumo-link">Voir les modèles</a>
    </Noeud>
  );
}

/** « Debian 13 », « Ubuntu 24.04 » : un disque n’a pas la place du nom et de la version complets. */
export function nomCourt({ family, version }: SystemeAppareil): string {
  const nom = famille(family).nom.replace(/ (Enterprise Linux|Server|Linux|Stream|VE)$/, "");
  return [nom, version?.split(".").slice(0, family === "ubuntu" ? 2 : 1).join(".")].filter(Boolean).join(" ");
}

function NoeudDisque({ a, d, large }: { a: FicheAppareil; d: DisqueAppareil; large?: boolean }) {
  const sante = santeDisque(d).etat;
  const installe = a.display_state === "installe" && a.system ? nomCourt(a.system) : null;
  const { contenu, systeme } = resumeDisque(d, a.inventory?.disks ?? [], installe);
  const partitions = lignesPartitions(d);
  return (
    <Noeud
      large={large ?? false}
      icone={<HardDriveIcon size={16} />}
      titre={<>{taille(d.size_bytes)} <span className="font-normal text-kumo-subtle">{contenu}</span></>}
      marque={sante === "surveiller" ? <Etiquette ton="alerte">À surveiller</Etiquette> : sante === "remplacer" ? <Etiquette ton="alerte">À remplacer</Etiquette> : systeme ? <Etiquette>Système</Etiquette> : undefined}
    >
      <Paire nom="Type">{typeDisque(d)}</Paire>
      {d.model && <Paire nom="Modèle">{d.model}</Paire>}
      {partitions.map((p) => <Paire key={p.nom} nom={p.contenu}>{p.taille}</Paire>)}
      {partitions.length === 0 && <Paire nom="Fichiers">{d.filesystem_status === "available" ? "Aucun détecté" : "Non lus"}</Paire>}
    </Noeud>
  );
}

const Inconnus = ({ className }: { className?: string }) => <div className={cn("rounded-xl border border-dashed border-kumo-line px-4 py-3 text-sm text-kumo-subtle", className)}>Disques : pas encore connus</div>;

const Fleche = () => <ArrowDownIcon size={16} aria-hidden="true" className="mx-auto my-0.5 text-kumo-subtle" />;

export function Schema({ a, moi }: { a: FicheAppareil; moi: Moi | undefined }) {
  const disques = a.inventory?.disks ?? [];
  const [premier] = disques;
  return (
    <section aria-label="Schéma de l’appareil" className="@container rounded-xl bg-kumo-canvas ring ring-kumo-hairline">
      <div className="hidden @min-[940px]:block">
        <Flow align="start" padding={{ x: 24, y: 40 }}>
          <Flow.Parallel align="end">
            <Flow.Node render={<div><NoeudReseau a={a} /></div>} />
            <Flow.Node render={<div><NoeudSysteme a={a} moi={moi} /></div>} />
            {modeleMontre(a, moi) && <Flow.Node render={<div><NoeudModele a={a} moi={moi} /></div>} />}
          </Flow.Parallel>
          <Flow.Node render={<div><NoeudAppareil a={a} /></div>} />
          {disques.length > 1 ? (
            <Flow.Parallel>
              {disques.map((d) => <Flow.Node key={d.path} render={<div><NoeudDisque a={a} d={d} /></div>} />)}
            </Flow.Parallel>
          ) : premier ? (
            <Flow.Node render={<div><NoeudDisque a={a} d={premier} /></div>} />
          ) : (
            <Flow.Node disabled render={<div><Inconnus className="w-[256px] @min-[1040px]:w-[268px]" /></div>} />
          )}
        </Flow>
      </div>
      <div className="flex flex-col gap-2 p-3 @min-[940px]:hidden">
        <NoeudReseau a={a} large />
        <NoeudSysteme a={a} moi={moi} large />
        <NoeudModele a={a} moi={moi} large />
        <Fleche />
        <NoeudAppareil a={a} large />
        <Fleche />
        {disques.map((d) => <NoeudDisque key={d.path} a={a} d={d} large />)}
        {disques.length === 0 && <Inconnus />}
      </div>
    </section>
  );
}
