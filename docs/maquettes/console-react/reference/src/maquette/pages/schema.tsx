/** Schéma d'un appareil : ce qui l'installe → l'appareil → ses disques. */
import { Flow, cn } from "@cloudflare/kumo";
import { ArrowDownIcon, CaretDownIcon, HardDriveIcon, ListChecksIcon, NetworkIcon, StackIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { Copiable, LogoFamille, iconeAppareil } from "../composants.tsx";
import { ETATS } from "../composants.tsx";
import type { Appareil, Disque } from "../donnees.ts";
import { nomAppareil, nomImage, trouverImage, useMaquette } from "../magasin.ts";
import { lien } from "../route.ts";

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

function NoeudAppareil({ a, large }: { a: Appareil; large?: boolean }) {
  const Icone = iconeAppareil(a);
  const pastille = { success: "bg-kumo-success", error: "bg-kumo-danger", warning: "bg-kumo-warning", neutral: "bg-kumo-contrast" }[ETATS[a.etat].ton];
  return (
    <div className={cn("rounded-xl bg-kumo-canvas p-[3px] ring ring-kumo-hairline", large ? "w-full" : "w-[248px] @min-[1040px]:w-[284px]")}>
      <div className="overflow-hidden rounded-[9px] bg-kumo-base ring ring-kumo-line">
        <div className="flex h-11 items-center gap-2.5 border-b border-kumo-hairline px-3">
          <Icone size={16} className="shrink-0 text-kumo-default" />
          <span className="min-w-0 flex-1 truncate text-base font-semibold text-kumo-default">{nomAppareil(a)}</span>
          <span role="img" aria-label={ETATS[a.etat].libelle} title={ETATS[a.etat].libelle} className={cn("size-2.5 shrink-0 rounded-full", pastille)} />
        </div>
        <div className="px-3 py-2.5 text-sm">
          <Paire nom="État">{ETATS[a.etat].libelle}</Paire>
          {a.memoire && <Paire nom="Mémoire">{a.memoire}</Paire>}
          {a.coeurs && <Paire nom="Processeur">{a.coeurs.split(",")[0]}</Paire>}
          {a.modele && <Paire nom="Démarrage">{a.micrologiciel}</Paire>}
        </div>
      </div>
    </div>
  );
}

function NoeudReseau({ a, large }: { a: Appareil; large?: boolean }) {
  return (
    <Noeud large={large ?? false} icone={<NetworkIcon size={16} />} titre="Démarrage par le réseau">
      <Paire nom="IP">{a.ip ? <Copiable valeur={a.ip} /> : "Aucune"}</Paire>
      <Paire nom="MAC"><Copiable valeur={a.mac} /></Paire>
      <Paire nom="Dernière fois">{a.vu}</Paire>
    </Noeud>
  );
}

function NoeudSysteme({ a, large }: { a: Appareil; large?: boolean }) {
  const operation = useMaquette().operations[a.id];
  const image = ["pret", "attendu", "inventaire", "aInventorier", "effacement"].includes(a.etat) ? undefined : trouverImage(a.image);
  const roles = { installe: "Installé", programmee: "Prévu", installation: "En cours", echec: "Échec", inconnu: "À vérifier" } as const;
  // Un test ou un effacement raté n’est pas un échec du système : un test n’y touche pas, un effacement le laisse incertain.
  const role = a.etat === "echec" && operation?.issue === "echec" ? (operation.type === "test" ? "Installé" : "À vérifier") : roles[a.etat as keyof typeof roles] ?? "";
  if (!image)
    return (
      <Noeud large={large ?? false} icone={<StackIcon size={16} />} titre="Aucun système choisi">
        <p className="m-0">Choisissez un système : il sera envoyé à l’appareil par le réseau.</p>
        {a.etat === "pret" && <a href={lien(`/appareils/${a.id}/installer`)} className="mt-1.5 inline-block text-kumo-link">Choisir un système</a>}
      </Noeud>
    );
  return (
    <Noeud large={large ?? false} icone={<LogoFamille id={image.famille} taille={16} />} titre={nomImage(image)} marque={role && <Etiquette>{role}</Etiquette>}>
      <Paire nom="Architecture">{image.architecture}</Paire>
      {image.taille && <Paire nom="Taille">{image.taille}</Paire>}
      {a.installeLe && a.etat === "installe" && <Paire nom="Installé">{a.installeLe}</Paire>}
    </Noeud>
  );
}

function NoeudModele({ a, large }: { a: Appareil; large?: boolean }) {
  const { modeles } = useMaquette();
  const modele = a.etat === "pret" ? undefined : modeles.find((m) => m.id === a.modeleId);
  if (!modele) return null;
  return (
    <Noeud large={large ?? false} icone={<ListChecksIcon size={16} />} titre={modele.nom} marque={<Etiquette>Modèle</Etiquette>}>
      <p className="m-0 text-pretty">{modele.resume}</p>
      <a href={lien("/systemes/modeles")} className="mt-1.5 inline-block text-kumo-link">Voir les modèles</a>
    </Noeud>
  );
}

function NoeudDisque({ d, large }: { d: Disque; large?: boolean }) {
  return (
    <Noeud
      large={large ?? false}
      icone={<HardDriveIcon size={16} />}
      titre={<>{d.taille} <span className="font-normal text-kumo-subtle">{d.contenu ?? "Vide"}</span></>}
      marque={d.sante === "a-surveiller" ? <Etiquette ton="alerte">À surveiller</Etiquette> : d.systeme ? <Etiquette>Système</Etiquette> : undefined}
    >
      <Paire nom="Type">{d.type}</Paire>
      <Paire nom="Modèle">{d.modele}</Paire>
      {d.partitions.map((p) => (
        <Paire key={p.nom} nom={p.contenu}>{p.taille}</Paire>
      ))}
      {d.partitions.length === 0 && <Paire nom="Fichiers">Aucun détecté</Paire>}
    </Noeud>
  );
}

export function Schema({ a }: { a: Appareil }) {
  const { modeles } = useMaquette();
  const avecModele = a.etat !== "pret" && modeles.some((m) => m.id === a.modeleId);
  return (
    <section aria-label="Schéma de l’appareil" className="@container rounded-xl bg-kumo-canvas ring ring-kumo-hairline">
      <div className="hidden @min-[940px]:block">
        <Flow align="start" padding={{ x: 24, y: 40 }}>
          <Flow.Parallel align="end">
            <Flow.Node render={<div><NoeudReseau a={a} /></div>} />
            <Flow.Node render={<div><NoeudSysteme a={a} /></div>} />
            {avecModele && <Flow.Node render={<div><NoeudModele a={a} /></div>} />}
          </Flow.Parallel>
          <Flow.Node render={<div><NoeudAppareil a={a} /></div>} />
          {a.disques.length > 1 ? (
            <Flow.Parallel>
              {a.disques.map((d) => (
                <Flow.Node key={d.id} render={<div><NoeudDisque d={d} /></div>} />
              ))}
            </Flow.Parallel>
          ) : a.disques[0] ? (
            <Flow.Node render={<div><NoeudDisque d={a.disques[0]} /></div>} />
          ) : (
            <Flow.Node disabled render={<div className="w-[256px] @min-[1040px]:w-[268px] rounded-xl border border-dashed border-kumo-line px-4 py-3 text-sm text-kumo-subtle">Disques : pas encore connus</div>} />
          )}
        </Flow>
      </div>
      <div className="flex flex-col gap-2 p-3 @min-[940px]:hidden">
        <NoeudReseau a={a} large />
        <NoeudSysteme a={a} large />
        {avecModele && <NoeudModele a={a} large />}
        <Fleche />
        <NoeudAppareil a={a} large />
        <Fleche />
        {a.disques.map((d) => (
          <NoeudDisque key={d.id} d={d} large />
        ))}
        {a.disques.length === 0 && <div className="rounded-xl border border-dashed border-kumo-line px-4 py-3 text-sm text-kumo-subtle">Disques : pas encore connus</div>}
      </div>
    </section>
  );
}

const Fleche = () => <ArrowDownIcon size={16} aria-hidden="true" className="mx-auto my-0.5 text-kumo-subtle" />;
