/** Le plein écran des parcours d’entrée, avant toute session : le sujet, l’étape du moment, l’avancement. */
import { Button, cn } from "@cloudflare/kumo";
import { CheckCircleIcon } from "@phosphor-icons/react";
import { useEffect, useRef, type ReactNode } from "react";
import marque from "../assets/marque.svg";

export function Cadrage({ titre, sousTitre, etapes, pied, children }: { titre: string; sousTitre?: ReactNode; etapes?: ReactNode; pied?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex h-dvh flex-col overflow-x-clip overflow-y-auto bg-kumo-canvas" id="contenu">
      <header className="relative z-1 flex h-[58px] shrink-0 items-center gap-2.5 px-4 text-kumo-default md:px-7">
        <img src={marque} alt="" className="size-6" />
        <span className="text-[15px] font-semibold tracking-[-0.01em]">PXE Tools</span>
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

/** L’avancement : la liste des étapes à droite, une barre sur téléphone. */
export function Repere({ etapes, etape }: { etapes: string[]; etape: number }) {
  return (
    <>
      <div className="lg:hidden">
        <p className="m-0 text-sm text-kumo-subtle">Étape {etape + 1} sur {etapes.length} : <span className="font-medium text-kumo-default">{etapes[etape]}</span></p>
        <div aria-hidden="true" className="mt-2 flex gap-1.5">
          {etapes.map((titre, i) => <span key={titre} className={cn("h-1 flex-1 rounded-full", i < etape ? "bg-kumo-success" : i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />)}
        </div>
      </div>
      <ol aria-label="Étapes" className="m-0 hidden list-none flex-col gap-3.5 p-0 text-sm lg:flex">
        {etapes.map((titre, i) => (
          <li key={titre} aria-current={i === etape ? "step" : undefined} className="flex gap-2.5">
            <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center">
              {i < etape ? <CheckCircleIcon size={16} weight="fill" className="text-kumo-success" /> : <span className={cn("size-2 rounded-full", i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />}
            </span>
            <span className={cn("leading-5", i === etape ? "font-medium text-kumo-default" : "text-kumo-subtle")}>{titre}{i < etape && <span className="sr-only">, terminé</span>}</span>
          </li>
        ))}
      </ol>
    </>
  );
}
