import { Badge, Button, Collapsible, InlineCopyText, LayerCard, LayerDialog, Loader, Tooltip, cn } from "@cloudflare/kumo";
import { CaretRightIcon, DesktopTowerIcon, LaptopIcon, HardDrivesIcon, QuestionIcon, type Icon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { famille, type Appareil, type Etat, type Famille, type Issue } from "./donnees.ts";

/* -------------------------------------------------------------------- Mise en page */

export function Page({ children, className, large }: { children: ReactNode; className?: string; large?: boolean }) {
  return <div className={cn("mx-auto w-full px-4 py-6 md:px-8 md:py-8", large ? "max-w-[1400px]" : "max-w-[1200px]", className)}>{children}</div>;
}

export function EnTete({ titre, etiquette, texte, actions }: { titre: ReactNode; etiquette?: ReactNode; texte?: ReactNode; actions?: ReactNode }) {
  return (
    <header className="mb-6 flex flex-wrap items-start justify-between gap-x-6 gap-y-4">
      <div className="min-w-0 max-w-[720px]">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          <h1 className="m-0 font-heading text-[28px] leading-9 font-semibold tracking-[-0.02em] text-kumo-default">{titre}</h1>
          {etiquette}
        </div>
        {texte && <p className="mt-1.5 mb-0 text-base text-pretty text-kumo-subtle">{texte}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2 max-sm:w-full max-sm:[&>*]:flex-1 max-sm:[&>*]:justify-center">{actions}</div>}
    </header>
  );
}

/** Titre de bloc et compteur, au-dessus d'une liste. */
export function TitreBloc({ children, nombre, lien }: { children: ReactNode; nombre?: number; lien?: ReactNode }) {
  return (
    <div className="flex h-9 items-center gap-2 text-sm text-kumo-subtle">
      <h2 className="m-0 text-sm font-medium text-kumo-subtle">{children}</h2>
      {nombre !== undefined && (
        <span className="chiffres inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-kumo-tint px-1.5 text-xs text-kumo-subtle ring ring-kumo-hairline">{nombre}</span>
      )}
      {lien && <span className="ml-auto">{lien}</span>}
    </div>
  );
}

/** Carte à bandeau : titre discret et commande au-dessus, contenu en dessous. */
export function Carte({ titre, commande, children, className, corps, pied }: { titre: ReactNode; commande?: ReactNode; children: ReactNode; className?: string; corps?: string; pied?: ReactNode }) {
  return (
    <LayerCard className={className ?? ""}>
      <LayerCard.Secondary className="flex min-h-[56px] items-center justify-between gap-3 py-3">
        <h2 className="m-0 min-w-0 text-sm font-medium text-kumo-subtle">{titre}</h2>
        {commande}
      </LayerCard.Secondary>
      <LayerCard.Primary className={cn("gap-0 p-4", corps)}>{children}</LayerCard.Primary>
      {pied && <LayerCard.Secondary className="min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">{pied}</LayerCard.Secondary>}
    </LayerCard>
  );
}

export function Touche({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded border border-kumo-line bg-kumo-base px-1.5 font-sans text-xs text-kumo-subtle">{children}</kbd>
  );
}

/** Liste « libellé : valeur » d'une carte de détails. */
export function Details({ lignes, className }: { lignes: { libelle: ReactNode; valeur: ReactNode }[]; className?: string }) {
  return (
    <dl className={cn("m-0 grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-x-4 gap-y-3 text-sm", className)}>
      {lignes.map((ligne, i) => (
        <div key={i} className="contents">
          <dt className="text-kumo-subtle">{ligne.libelle}</dt>
          <dd className="m-0 min-w-0 text-kumo-default">{ligne.valeur}</dd>
        </div>
      ))}
    </dl>
  );
}

export function Aide({ children, sujet }: { children: ReactNode; sujet: string }) {
  return (
    <Tooltip
      content={<span className="block max-w-64 text-pretty">{children}</span>}
      render={
        <button type="button" aria-label={`Aide : ${sujet}`} className="inline-flex size-6 shrink-0 cursor-help items-center justify-center rounded text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
          <QuestionIcon size={15} />
        </button>
      }
    />
  );
}

/** Donnée technique à recopier : jamais coupée, copiable d'un clic. */
export function Copiable({ valeur }: { valeur: string }) {
  return (
    <InlineCopyText variant="mono" className="donnee" labels={{ copyAction: `Copier ${valeur}`, copied: "Copié" }}>
      {valeur}
    </InlineCopyText>
  );
}

/** Sans HTTPS, le navigateur retire `navigator.clipboard` : la console s’ouvre aussi en HTTP sur un réseau local. */
async function copier(texte: string) {
  if (navigator.clipboard) return navigator.clipboard.writeText(texte);
  const zone = document.createElement("textarea");
  zone.value = texte;
  zone.style.position = "fixed";
  zone.style.opacity = "0";
  // Dans la fenêtre ouverte, et non dans la page : une fenêtre modale reprend le focus à ce qui est dehors.
  const actif = document.activeElement as HTMLElement | null;
  (actif?.parentElement ?? document.body).append(zone);
  zone.select();
  document.execCommand("copy");
  zone.remove();
  actif?.focus();
}

/** Le mot à saisir pour confirmer : il se lit dans la phrase, un clic le copie. */
export function MotACopier({ mot }: { mot: string }) {
  const [copie, setCopie] = useState(false);
  return (
    <span className="whitespace-nowrap">
      <span
        role="button" tabIndex={0} title="Copier"
        onClick={(e) => { e.preventDefault(); void copier(mot).then(() => { setCopie(true); window.setTimeout(() => setCopie(false), 1600); }); }}
        onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); e.currentTarget.click(); } }}
        className="donnee cursor-pointer rounded-sm font-semibold text-kumo-default underline decoration-dotted decoration-current underline-offset-4 select-text hover:decoration-solid focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"
      >
        {mot}
      </span>
      <span role="status" className="text-kumo-subtle">{copie ? " Copié" : ""}</span>
    </span>
  );
}

export function Depliable({ titre, children }: { titre: string; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(false);
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
      <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{titre}</Button>} />
      <Collapsible.Panel><div className="flex flex-col gap-4 pt-3 pb-1">{children}</div></Collapsible.Panel>
    </Collapsible.Root>
  );
}

/* ----------------------------------------------------------------------- Identité */

export function LogoFamille({ id, taille = 20, className }: { id: Famille; taille?: number; className?: string }) {
  const { logo } = famille(id);
  const windows = id === "windows";
  // Trois logos sont presque noirs : en thème sombre, on les éclaircit sans changer leur teinte.
  const sombre = id === "fedora" || id === "centos" || id === "alpine";
  return (
    <span className={cn("inline-flex shrink-0 items-center justify-center overflow-hidden", className)} style={{ width: taille, height: taille }}>
      {windows ? (
        // Le fichier contient le symbole et le nom : on ne montre que le symbole (135 px sur 1000).
        <span className="size-full" style={{ backgroundImage: `url(${logo})`, backgroundSize: `${taille * 0.86 * (1000 / 137)}px auto`, backgroundPosition: `${-(133 / 1000) * taille * 0.86 * (1000 / 137) + taille * 0.07}px ${-(133 / 1000) * taille * 0.86 * (1000 / 137) + taille * 0.07}px` }} />
      ) : (
        <img src={logo} alt="" className={cn("block size-full object-contain", sombre && "eclaircir")} />
      )}
    </span>
  );
}

/** Pictogramme encadré, comme en tête de chaque ligne de liste. */
export function Cadre({ children, taille = "base", className }: { children: ReactNode; taille?: "sm" | "base" | "lg"; className?: string }) {
  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center justify-center rounded-lg bg-kumo-base text-kumo-subtle ring ring-kumo-hairline",
        taille === "sm" && "size-7 rounded-md",
        taille === "base" && "size-9",
        taille === "lg" && "size-11 rounded-xl",
        className,
      )}
    >
      {children}
    </span>
  );
}

export const iconeAppareil = (a: Appareil): Icon => {
  if (/Latitude/.test(a.modele)) return LaptopIcon;
  if (/PowerEdge|SYS-/.test(a.modele)) return HardDrivesIcon;
  return DesktopTowerIcon;
};

/* ------------------------------------------------------------------------- États */

type Ton = "success" | "error" | "warning" | "neutral";

export const ETATS: Record<Etat, { libelle: string; ton: Ton; actif?: boolean; explication: string }> = {
  attendu: { libelle: "Jamais démarré", ton: "neutral", explication: "Déclaré à la main. Il apparaîtra au complet dès son premier démarrage par le réseau." },
  inventaire: { libelle: "Inventaire en cours", ton: "neutral", actif: true, explication: "TWT Deploy lit le matériel. Cela prend une à deux minutes." },
  pret: { libelle: "Prêt à installer", ton: "neutral", explication: "Le matériel est connu. Vous pouvez choisir un système." },
  programmee: { libelle: "Installation programmée", ton: "warning", explication: "L’installation commencera au prochain démarrage par le réseau." },
  installation: { libelle: "Installation en cours", ton: "neutral", actif: true, explication: "L’appareil reçoit son système." },
  installe: { libelle: "Installé", ton: "success", explication: "Un système a été installé par TWT Deploy." },
  echec: { libelle: "Échec", ton: "error", explication: "La dernière opération n’est pas allée au bout." },
  effacement: { libelle: "Effacement en cours", ton: "neutral", actif: true, explication: "TWT Deploy efface les disques demandés. Cela ne s’annule pas." },
  diagnostic: { libelle: "Test en cours", ton: "neutral", actif: true, explication: "TWT Deploy vérifie les disques." },
  inconnu: { libelle: "Résultat inconnu", ton: "warning", explication: "Le suivi a été clôturé avant la fin. Vérifiez l’écran de l’appareil, puis indiquez son état." },
  aInventorier: { libelle: "À inventorier", ton: "warning", explication: "Vu sur le réseau, mais son matériel n’a pas été relevé. Refaites l’inventaire." },
};

function Pastille({ ton, actif, children }: { ton: Ton; actif?: boolean | undefined; children: ReactNode }) {
  if (actif)
    return (
      <Badge variant="outline" className="whitespace-nowrap">
        <span className="inline-flex items-center gap-1.5">
          <Loader size={11} aria-hidden="true" />
          {children}
        </span>
      </Badge>
    );
  return (
    <Badge variant={ton} appearance="dot" className="whitespace-nowrap">
      {children}
    </Badge>
  );
}

export function BadgeEtat({ etat }: { etat: Etat }) {
  const e = ETATS[etat];
  return (
    <Pastille ton={e.ton} actif={e.actif}>
      {e.libelle}
    </Pastille>
  );
}

export const ISSUES: Record<Issue, { libelle: string; ton: Ton; actif?: boolean }> = {
  attente: { libelle: "En attente", ton: "warning" },
  encours: { libelle: "En cours", ton: "neutral", actif: true },
  reussie: { libelle: "Réussie", ton: "success" },
  echec: { libelle: "Échec", ton: "error" },
  annulee: { libelle: "Annulée", ton: "neutral" },
  cloturee: { libelle: "Suivi clôturé", ton: "neutral" },
};

export function BadgeIssue({ issue }: { issue: Issue }) {
  const e = ISSUES[issue];
  return (
    <Pastille ton={e.ton} actif={e.actif}>
      {e.libelle}
    </Pastille>
  );
}

/* ------------------------------------------------------------------- Confirmation */

export interface PropsConfirmation {
  /** Libellé du bouton qui ferme sans rien faire. */
  retour?: string;
  ouvert: boolean;
  fermer: () => void;
  titre: string;
  texte: ReactNode;
  action: string;
  danger?: boolean;
  bloque?: boolean;
  surAction: () => void;
  children?: ReactNode;
}

export function Confirmation({ ouvert, fermer, titre, texte, action, danger, bloque, surAction, children, retour = "Annuler" }: PropsConfirmation) {
  return (
    <LayerDialog.Alert open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content>
        <LayerDialog.Title>{titre}</LayerDialog.Title>
        {children ? <LayerDialog.Description>{texte}</LayerDialog.Description> : null}
        <LayerDialog.Body>{children ?? <p className="m-0 text-base text-pretty text-kumo-default">{texte}</p>}</LayerDialog.Body>
        <LayerDialog.Actions dismissLabel={retour}>
          <LayerDialog.Action
            {...(danger ? { variant: "destructive" as const } : {})}
            disabled={bloque ?? false}
            onClick={() => {
              surAction();
              fermer();
            }}
          >
            {action}
          </LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Alert>
  );
}

export function BoutonDoc({ children = "Documentation", surClic }: { children?: ReactNode; surClic: () => void }) {
  return (
    <Button size="xs" variant="outline" onClick={surClic} className="rounded-full!">
      {children}
    </Button>
  );
}
