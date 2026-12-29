/** Le plein écran des parcours d’entrée, avant toute session : le sujet, l’étape du moment, l’avancement. */
import { Button, Collapsible, LinkButton, Loader, cn } from "@cloudflare/kumo";
import { ArrowLeftIcon, CaretRightIcon, CheckCircleIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import marque from "../assets/marque.svg";
import { Cadre } from "../composants.tsx";
import { Mention } from "../mention.tsx";

/** De quel serveur il s’agit : plusieurs consoles peuvent être ouvertes côte à côte. */
export const SERVEUR = <>Serveur <span className="donnee">{typeof window === "undefined" ? "" : window.location.hostname}</span></>;

export function Cadrage({ titre, sousTitre, etapes, pied, children }: { titre: string; sousTitre?: ReactNode; etapes?: ReactNode; pied?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex h-dvh flex-col overflow-x-clip overflow-y-auto bg-kumo-canvas" id="contenu">
      <header className="relative z-1 flex h-[58px] shrink-0 items-center gap-2.5 px-4 text-kumo-default md:px-7">
        <img src={marque} alt="" className="size-6" />
        <span className="text-[15px] font-semibold tracking-[-0.01em]">TWT Deploy</span>
      </header>
      <main className="relative mx-auto grid w-full max-w-[1440px] flex-1 content-start gap-x-14 px-4 pt-4 pb-16 lg:grid-cols-[1fr_540px_1fr] lg:px-7 lg:pt-[58px]">
        <Guides />
        <div className="relative pb-5 lg:pt-7 lg:pb-0 lg:text-right">
          <h1 className="m-0 text-base font-medium text-kumo-default">{titre}</h1>
          {sousTitre && <div className="mt-0.5 text-sm text-kumo-subtle">{sousTitre}</div>}
        </div>
        <div className="relative min-w-0 lg:pt-7">
          {children}
          {pied && <div className="mt-5 px-2 text-center text-sm text-pretty text-kumo-subtle">{pied}</div>}
        </div>
        <div className="relative max-lg:order-first max-lg:pb-3 lg:pt-7">{etapes}</div>
      </main>
      <footer className="relative shrink-0 px-4 pb-5 text-center"><Mention /></footer>
    </div>
  );
}

/** Filets de guidage et petits carrés aux croisements. */
function Guides() {
  const carre = "absolute size-2 rounded-[2px] bg-kumo-canvas ring ring-kumo-line";
  return (
    <div aria-hidden="true" className="pointer-events-none absolute inset-0 max-lg:hidden">
      <div className="absolute top-[58px] left-[-100vw] h-px w-[300vw] border-t border-dashed border-kumo-line" />
      <div className="absolute top-[-58px] left-[calc(50%-298px)] h-[max(100%,100dvh)] border-l border-dashed border-kumo-line" />
      <div className="absolute top-[-58px] left-[calc(50%+298px)] h-[max(100%,100dvh)] border-l border-dashed border-kumo-line" />
      <span className={cn(carre, "top-[54px] left-[calc(50%-302px)]")} />
      <span className={cn(carre, "top-[54px] left-[calc(50%+294px)]")} />
    </div>
  );
}

export function Carte({ titre, texte, children }: { titre: string; texte?: ReactNode; children?: ReactNode }) {
  const carte = useRef<HTMLElement>(null);
  const reference = useRef<HTMLHeadingElement>(null);
  // Le lecteur d’écran doit annoncer la nouvelle carte : seul un déplacement du focus dans le DOM le permet.
  // Un champ qui vient de le prendre le garde.
  useEffect(() => {
    if (!carte.current?.contains(document.activeElement)) reference.current?.focus({ preventScroll: true });
  }, [titre]);
  return (
    <section ref={carte} className="rounded-2xl bg-kumo-base p-5 ring ring-kumo-line sm:p-7">
      <h2 ref={reference} tabIndex={-1} className="m-0 text-lg leading-6 font-semibold text-kumo-default outline-none">{titre}</h2>
      {texte && <p className="mt-1 mb-0 text-base text-pretty text-kumo-subtle">{texte}</p>}
      {children && <div className="mt-6">{children}</div>}
    </section>
  );
}

/** Les actions d’une carte : la principale à droite, sur toute la largeur d’un téléphone. */
export const Actions = ({ children }: { children: ReactNode }) => (
  <div className="mt-7 flex items-center justify-end gap-3 max-sm:flex-col-reverse max-sm:items-stretch max-sm:[&>*]:w-full max-sm:[&>*]:justify-center">{children}</div>
);

export const Occupe = ({ reessayer }: { reessayer: () => void }) => (
  <Carte titre="Le serveur est occupé" texte="Une configuration ou une mise à jour est déjà en cours, peut-être dans un autre onglet. Attendez qu’elle se termine.">
    <Actions><Button variant="primary" onClick={reessayer}>Réessayer</Button></Actions>
  </Carte>
);

/** Revient à l’étape précédente ; la suite est à droite. */
export const Retour = ({ vers, children }: { vers: string; children?: ReactNode }) => (
  <div className="mt-7 flex items-center justify-between gap-3 max-sm:flex-col-reverse max-sm:items-stretch max-sm:[&>*]:w-full max-sm:[&>*]:justify-center">
    <LinkButton href={vers} variant="ghost" className="sm:-ml-3"><ArrowLeftIcon size={16} />Retour</LinkButton>
    {children}
  </div>
);

export function Choix({ icone, titre, texte, choisi, bloque, surClic }: { icone: ReactNode; titre: string; texte: string; choisi?: boolean; bloque?: boolean; surClic: () => void }) {
  return (
    <li>
      <button
        type="button" disabled={bloque} aria-current={choisi ? "true" : undefined} onClick={surClic}
        className={cn("group flex w-full cursor-pointer items-center gap-3.5 rounded-xl bg-kumo-base px-3.5 py-3 text-left ring ring-kumo-line transition-colors hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none disabled:cursor-wait", choisi && "ring-2 ring-kumo-contrast")}
      >
        <Cadre>{icone}</Cadre>
        <span className="min-w-0 flex-1">
          <span className="block text-base font-medium text-kumo-default">{titre}</span>
          <span className="mt-0.5 block text-sm text-pretty text-kumo-subtle">{texte}</span>
        </span>
        <CaretRightIcon size={14} className="shrink-0 text-kumo-subtle transition-transform group-hover:translate-x-0.5" />
      </button>
    </li>
  );
}

/** Une ligne de récapitulatif, dans un `dl`. */
export const Valeur = ({ libelle, children }: { libelle: string; children: ReactNode }) => (
  <div className="flex gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
    <dt className="w-28 shrink-0 text-kumo-subtle">{libelle}</dt>
    <dd className="m-0 min-w-0 flex-1 text-kumo-default">{children}</dd>
  </div>
);

export interface Phase {
  titre: string;
  etat: "faite" | "encours" | "attente";
  detail?: ReactNode;
}

/** Une attente découpée : ce qui est fait, ce qui se passe, ce qui reste. */
export const Phases = ({ phases }: { phases: Phase[] }) => (
  <ol className="m-0 list-none overflow-hidden rounded-xl p-0 ring ring-kumo-hairline">
    {phases.map(({ titre, etat, detail }) => (
      <li key={titre} aria-current={etat === "encours" ? "step" : undefined} className="flex gap-3 border-t border-kumo-hairline px-4 py-3 text-base first:border-t-0">
        <span className="flex h-6 w-5 shrink-0 items-center justify-center">
          {etat === "faite" ? <CheckCircleIcon size={18} weight="fill" className="text-kumo-success" aria-label="Fait" /> : etat === "encours" ? <Loader size={16} aria-label="En cours" /> : <span className="size-2 rounded-full bg-kumo-fill" />}
        </span>
        <div className="min-w-0 flex-1">
          <div className={cn("leading-6", etat === "encours" ? "font-medium text-kumo-default" : "text-kumo-subtle")}>{titre}</div>
          {detail && <div className="text-sm text-pretty text-kumo-subtle">{detail}</div>}
        </div>
      </li>
    ))}
  </ol>
);

/** `force` : une erreur à l’intérieur ne doit pas rester cachée. */
export function Depliable({ titre, depart, force, children }: { titre: string; depart: boolean; force: boolean; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(depart);
  const montre = ouvert || force;
  return (
    <Collapsible.Root open={montre} onOpenChange={setOuvert}>
      <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", montre && "rotate-90")} />{titre}</Button>} />
      <Collapsible.Panel><div className="flex flex-col gap-4 pt-3">{children}</div></Collapsible.Panel>
    </Collapsible.Root>
  );
}

export interface Etape {
  titre: string;
  /** La réponse donnée, une fois l’étape passée. */
  valeur?: string | undefined;
  /** Où la rouvrir. Absente pour le code et le compte, qui ne se reprennent pas. */
  adresse?: string;
}

/** L’avancement : la liste des étapes à droite, une barre sur téléphone. */
export function Repere({ etapes, etape }: { etapes: Etape[]; etape: number }) {
  return (
    <>
      <div className="lg:hidden">
        <p className="m-0 text-sm text-kumo-subtle">Étape {etape + 1} sur {etapes.length} : <span className="font-medium text-kumo-default">{etapes[etape]?.titre}</span></p>
        <div aria-hidden="true" className="mt-2 flex gap-1.5">
          {etapes.map(({ titre }, i) => <span key={titre} className={cn("h-1 flex-1 rounded-full", i < etape ? "bg-kumo-success" : i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />)}
        </div>
      </div>
      <ol aria-label="Étapes" className="m-0 hidden list-none flex-col gap-3.5 p-0 text-sm lg:flex">
        {etapes.map(({ titre, valeur, adresse }, i) => {
          const faite = i < etape;
          const contenu = (
            <>
              <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center">
                {faite ? <CheckCircleIcon size={16} weight="fill" className="text-kumo-success" /> : <span className={cn("size-2 rounded-full", i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />}
              </span>
              <span className="min-w-0">
                <span className={cn("block leading-5", i === etape ? "font-medium text-kumo-default" : "text-kumo-subtle", faite && adresse && "group-hover:underline")}>{titre}{faite && <span className="sr-only">, terminé</span>}</span>
                {faite && valeur && <span className="block break-words text-kumo-default">{valeur}</span>}
              </span>
            </>
          );
          return (
            <li key={titre} aria-current={i === etape ? "step" : undefined}>
              {faite && adresse ? <a href={adresse} className="group flex gap-2.5 rounded text-inherit no-underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{contenu}</a> : <span className="flex gap-2.5">{contenu}</span>}
            </li>
          );
        })}
      </ol>
    </>
  );
}
