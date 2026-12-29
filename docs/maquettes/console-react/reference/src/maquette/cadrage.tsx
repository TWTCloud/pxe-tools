/** Le plein écran des parcours : installer un appareil, premier démarrage, connexion, nouveau port. */
import { Button, LinkButton, cn } from "@cloudflare/kumo";
import { ArrowLeftIcon, CaretRightIcon, CheckCircleIcon, CheckIcon, ProhibitIcon, XIcon } from "@phosphor-icons/react";
import { useEffect, useRef, type ReactNode } from "react";
import marque from "./assets/marque.svg";
import { lien } from "./route.ts";

interface PropsCadrage {
  titre: string;
  sousTitre?: ReactNode;
  etapes?: ReactNode;
  pied?: ReactNode;
  children: ReactNode;
  /** Absent avant la connexion : il n’y a pas encore de console où revenir. */
  fermer?: { vers: string; libelle: string };
  /** Commandes propres à la maquette, à droite de l’en-tête. */
  outils?: ReactNode;
}

const classeMarque = "flex items-center gap-2.5 rounded-lg text-kumo-default no-underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none";

/** Plein écran, trois colonnes : le sujet, le choix du moment, l'avancement. */
export function Cadrage({ titre, sousTitre, etapes, pied, children, fermer, outils }: PropsCadrage) {
  const nom = (
    <>
      <img src={marque} alt="" className="size-6" />
      <span className="text-[15px] font-semibold tracking-[-0.01em]">TWT Deploy</span>
    </>
  );
  return (
    <div className="flex h-dvh flex-col overflow-x-clip overflow-y-auto bg-kumo-canvas" id="contenu">
      <header className="relative z-1 flex h-[58px] shrink-0 items-center justify-between px-4 md:px-7">
        {fermer ? <a href={lien("/")} className={classeMarque}>{nom}</a> : <span className={classeMarque}>{nom}</span>}
        {fermer && <LinkButton href={lien(fermer.vers)} variant="ghost" shape="square" aria-label={fermer.libelle}><XIcon size={18} /></LinkButton>}
        {outils}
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

export function CarteChoix({ titre, texte, children }: { titre: string; texte?: ReactNode; children?: ReactNode }) {
  const reference = useRef<HTMLHeadingElement>(null);
  // Le lecteur d’écran doit annoncer la nouvelle étape : seul un déplacement du focus dans le DOM le permet.
  useEffect(() => { reference.current?.focus({ preventScroll: true }); }, [titre]);
  return (
    <section className="rounded-2xl bg-kumo-base p-5 ring ring-kumo-line sm:p-7">
      <h2 ref={reference} tabIndex={-1} className="m-0 text-lg leading-6 font-semibold text-kumo-default outline-none">{titre}</h2>
      {texte && <p className="mt-1 mb-0 text-base text-pretty text-kumo-subtle">{texte}</p>}
      {children && <div className="mt-6">{children}</div>}
    </section>
  );
}

export function Choix({ icone, titre, texte, fin, choisi, refuse, surClic }: { icone: ReactNode; titre: ReactNode; texte?: ReactNode; fin?: ReactNode; choisi?: boolean; refuse?: boolean; surClic: () => void }) {
  return (
    <li>
      <button
        type="button"
        disabled={refuse}
        aria-current={choisi ? "true" : undefined}
        onClick={surClic}
        className={cn(
          "group flex w-full items-center gap-3.5 rounded-xl px-3.5 py-3 text-left ring transition-colors focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none",
          refuse ? "cursor-not-allowed bg-kumo-canvas ring-kumo-hairline" : "cursor-pointer bg-kumo-base ring-kumo-line hover:bg-kumo-tint",
          choisi && "ring-2 ring-kumo-contrast",
        )}
      >
        <span className={cn(refuse && "opacity-45 grayscale")}>{icone}</span>
        <span className="min-w-0 flex-1">
          <span className={cn("block text-base font-medium", refuse ? "text-kumo-subtle" : "text-kumo-default")}>{titre}</span>
          {texte && <span className="mt-0.5 block text-sm text-pretty text-kumo-subtle">{texte}</span>}
        </span>
        {fin ?? (refuse ? <ProhibitIcon size={16} className="shrink-0 text-kumo-subtle" /> : <CaretRightIcon size={14} className="shrink-0 text-kumo-subtle transition-transform group-hover:translate-x-0.5" />)}
      </button>
    </li>
  );
}

interface PropsRepere<Id extends string> {
  etapes: { id: Id; titre: string }[];
  etape: number;
  valeurs: (string | undefined)[];
  /** Absent : aucune étape terminée ne se rouvre. */
  revenir?: ((id: Id) => void) | undefined;
  /** Les étapes avant celle-ci sont closes : le compte créé et le code accepté ne se reprennent pas. */
  closes?: number;
  /** Parcours unique et long : coches vertes, et une barre d’avancement sur téléphone. */
  marque?: boolean;
}

export function Repere<Id extends string>({ etapes, etape, valeurs, revenir, closes = 0, marque: appuye }: PropsRepere<Id>) {
  const courante = etapes[etape];
  return (
    <>
      {appuye ? (
        <div className="lg:hidden">
          <p className="m-0 text-sm text-kumo-subtle">Étape {etape + 1} sur {etapes.length} : <span className="font-medium text-kumo-default">{courante?.titre}</span></p>
          <div aria-hidden="true" className="mt-2 flex gap-1.5">
            {etapes.map((e, i) => <span key={e.id} className={cn("h-1 flex-1 rounded-full", i < etape ? "bg-kumo-success" : i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />)}
          </div>
        </div>
      ) : (
        <p className="m-0 text-sm text-kumo-subtle lg:hidden">Étape {etape + 1} sur {etapes.length}</p>
      )}
      <ol aria-label="Étapes" className="m-0 hidden list-none flex-col gap-3.5 p-0 text-sm lg:flex">
        {etapes.map((e, i) => {
          const faite = i < etape;
          const rouvrable = faite && i >= closes && revenir;
          const contenu = (
            <>
              {appuye ? (
                <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center">
                  {faite ? <CheckCircleIcon size={16} weight="fill" className="text-kumo-success" /> : <span className={cn("size-2 rounded-full", i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />}
                </span>
              ) : (
                <span className="mt-[5px] flex size-2.5 shrink-0 items-center justify-center">
                  {faite ? <CheckIcon size={12} weight="bold" className="text-kumo-subtle" /> : <span className={cn("size-1.5 rounded-full", i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />}
                </span>
              )}
              <span className="min-w-0">
                <span className={cn("block leading-5", i === etape ? "font-medium text-kumo-default" : "text-kumo-subtle", rouvrable && "group-hover:underline")}>{e.titre}{appuye && faite && <span className="sr-only">, terminé</span>}</span>
                {faite && valeurs[i] && <span className="block text-kumo-default">{valeurs[i]}</span>}
              </span>
            </>
          );
          return (
            <li key={e.id} aria-current={i === etape ? "step" : undefined}>
              {rouvrable ? (
                <button type="button" onClick={() => revenir(e.id)} className="group flex cursor-pointer gap-2.5 rounded text-left focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{contenu}</button>
              ) : (
                <span className="flex gap-2.5">{contenu}</span>
              )}
            </li>
          );
        })}
      </ol>
    </>
  );
}

export function Retour({ vers, children }: { vers: () => void; children?: ReactNode }) {
  return (
    <div className="mt-7 flex items-center justify-between gap-3 max-sm:flex-col-reverse max-sm:items-stretch max-sm:[&>*]:w-full max-sm:[&>*]:justify-center">
      <Button type="button" variant="ghost" className="sm:-ml-3" onClick={vers}><ArrowLeftIcon size={16} />Retour</Button>
      {children}
    </div>
  );
}

/** Les actions d’une carte : la principale à droite, sur toute la largeur d’un téléphone. */
export const Actions = ({ children }: { children: ReactNode }) => (
  <div className="mt-7 flex items-center justify-end gap-3 max-sm:flex-col-reverse max-sm:items-stretch max-sm:[&>*]:w-full max-sm:[&>*]:justify-center">{children}</div>
);
