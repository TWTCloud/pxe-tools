import { Badge, Button, Input, LayerCard, LayerDialog, Loader, Table, Text, Tooltip, cn } from "@cloudflare/kumo";
import { CheckIcon, CopySimpleIcon, DesktopTowerIcon, HardDrivesIcon, LaptopIcon, QuestionIcon, TerminalWindowIcon, type Icon } from "@phosphor-icons/react";
import { useRef, useState, type ComponentProps, type MouseEvent, type ReactNode, type RefObject } from "react";
import { SessionTerminee } from "./api/client.ts";
import type { AppareilResume, EtatAppareil, Famille, GenreOperation, Issue } from "./api/types.ts";
import { copier, filtrerClics } from "./copie.ts";
import { creerGarde, messageDEchec } from "./envoi.ts";
import { famille } from "./systemes.ts";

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

/** Carte à bandeau : titre discret et commande au-dessus, contenu en dessous. */
export function Carte({ titre, commande, children, className, corps }: { titre: ReactNode; commande?: ReactNode; children: ReactNode; className?: string; corps?: string }) {
  return (
    <LayerCard className={className ?? ""}>
      <LayerCard.Secondary className="flex min-h-[56px] items-center justify-between gap-3 py-3">
        <h2 className="m-0 min-w-0 text-sm font-medium text-kumo-subtle">{titre}</h2>
        {commande}
      </LayerCard.Secondary>
      <LayerCard.Primary className={cn("gap-0 p-4", corps)}>{children}</LayerCard.Primary>
    </LayerCard>
  );
}

export function Touche({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded border border-kumo-line bg-kumo-base px-1.5 font-sans text-xs text-kumo-subtle">{children}</kbd>
  );
}

/** Liste « libellé : valeur » d’une carte de détails. */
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
        <button type="button" aria-label={`Aide : ${sujet}`} className="inline-flex size-6 shrink-0 cursor-help items-center justify-center rounded text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
          <QuestionIcon size={15} />
        </button>
      }
    />
  );
}

/** La valeur seule : sélectionner le bouton emporterait un blanc de mise en page sous Firefox et WebKit. */
function selectionner(bouton: HTMLElement) {
  const valeur = bouton.querySelector("[data-valeur]");
  if (valeur) getSelection()?.selectAllChildren(valeur);
}

/** Clic sur un texte copiable : « Copié » seulement si la copie a réussi, sinon le texte reste sélectionné. */
function useCopie(texte: string, retour?: RefObject<HTMLElement | null>) {
  const [clics] = useState(filtrerClics);
  const retrait = useRef<ReturnType<typeof setTimeout>>(undefined);
  const [copie, setCopie] = useState(false);

  const cliquer = async (bouton: HTMLButtonElement) => {
    const cible = retour?.current ?? bouton;
    const reussie = await copier(texte, bouton.parentElement ?? bouton, cible);
    clearTimeout(retrait.current);
    setCopie(reussie);
    if (!reussie) {
      bouton.focus({ preventScroll: true });
      selectionner(bouton);
      return;
    }
    retrait.current = setTimeout(() => setCopie(false), 2000);
    cible.focus({ preventScroll: true });
  };

  return {
    copie,
    bouton: {
      type: "button" as const,
      // Pas `onPointerDown` : après un glissé, WebKit peut envoyer un clic sans `pointerdown`.
      onMouseDown: (e: MouseEvent) => clics.appui(e),
      onClick: (e: MouseEvent<HTMLButtonElement>) => {
        // Retenu tout de suite : `currentTarget` est vide quand le délai s’achève.
        const bouton = e.currentTarget;
        clics.clic(e, () => void cliquer(bouton));
      },
      // La sélection d’un mot dans un bouton diffère d’un navigateur à l’autre : la poser nous-mêmes.
      onDoubleClick: (e: MouseEvent<HTMLButtonElement>) => {
        clics.annuler();
        selectionner(e.currentTarget);
      },
    },
  };
}

/** Donnée technique à recopier : jamais coupée, copiable d’un clic. `encadre` : en champ, marque toujours visible. */
export function Copiable({ valeur, nom = `Copier ${valeur}`, encadre = false, iconeSeule = false }: {
  valeur: string; nom?: string; encadre?: boolean; iconeSeule?: boolean;
}) {
  const { copie, bouton } = useCopie(valeur);
  const Marque = copie ? CheckIcon : CopySimpleIcon;
  return (
    // Pas les composants de copie de Kumo : sans `navigator.clipboard` ou sur un refus, ils ne copient pas toujours.
    <span className="contents">
      <button
        {...bouton}
        aria-label={copie ? "Copié" : nom}
        className={cn(
          "donnee group/copie flex min-w-0 max-w-full cursor-pointer select-none items-center gap-1 focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none",
          encadre ? "justify-between rounded-lg border border-kumo-line bg-kumo-base px-4 py-2" : "rounded-xs border-0 bg-transparent p-0",
          iconeSeule && "size-6 shrink-0 justify-center",
        )}
      >
        <Text variant="mono" as="span" truncate>
          {/* `select-all` : Chrome ne démarre pas toujours une sélection dans un bouton. */}
          <span data-valeur className={iconeSeule ? "sr-only" : "select-all"}>{valeur}</span>
        </Text>
        <Marque
          aria-hidden="true"
          size={14}
          className={cn("shrink-0", !encadre && !iconeSeule && !copie && "opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 group-hover/copie:opacity-100 group-focus-visible/copie:opacity-100 motion-reduce:transition-none")}
        />
      </button>
      {/* Hors du bouton : `select-all` emporterait « Copié » avec la valeur. */}
      <span className="sr-only" aria-live="polite">{copie ? "Copié" : ""}</span>
    </span>
  );
}

export function BoutonDoc({ children = "Documentation", surClic }: { children?: ReactNode; surClic: () => void }) {
  return (
    <Button size="xs" variant="outline" onClick={surClic} className="rounded-full!">
      {children}
    </Button>
  );
}

/* ----------------------------------------------------------------- Cases à cocher */

// Kumo nomme en anglais les cases de ses tableaux (« Select row ») : le libellé français est donc exigé ici.
// `aria-label` ne suffit pas, il nomme la cellule et non la case.

export function CaseLigne({ libelle, ...reste }: Omit<ComponentProps<typeof Table.CheckCell>, "label" | "aria-label"> & { libelle: string }) {
  return <Table.CheckCell label={libelle} {...reste} />;
}

export function CaseEntete({ libelle = "Tout sélectionner", ...reste }: Omit<ComponentProps<typeof Table.CheckHead>, "label" | "aria-label"> & { libelle?: string }) {
  return <Table.CheckHead label={libelle} {...reste} />;
}

/* ----------------------------------------------------------------------- Identité */

export function LogoFamille({ id, taille = 20, className }: { id: Famille; taille?: number; className?: string }) {
  const { logo } = famille(id);
  const windows = id === "windows";
  // Trois logos sont presque noirs : en thème sombre, on les éclaircit sans changer leur teinte.
  const sombre = id === "fedora" || id === "centos" || id === "alpine";
  return (
    <span className={cn("inline-flex shrink-0 items-center justify-center overflow-hidden", className)} style={{ width: taille, height: taille }}>
      {!logo ? (
        <TerminalWindowIcon size={taille} aria-hidden />
      ) : windows ? (
        // Le fichier contient le symbole et le nom : on ne montre que le symbole (135 px sur 1000).
        <span className="size-full" style={{ backgroundImage: `url(${logo})`, backgroundSize: `${taille * 0.86 * (1000 / 137)}px auto`, backgroundPosition: `${-(133 / 1000) * taille * 0.86 * (1000 / 137) + taille * 0.07}px ${-(133 / 1000) * taille * 0.86 * (1000 / 137) + taille * 0.07}px` }} />
      ) : (
        <img src={logo} alt="" className={cn("block size-full object-contain", sombre && "eclaircir")} />
      )}
    </span>
  );
}

/** Pictogramme encadré, comme en tête de chaque ligne de liste. */
export function Cadre({ children }: { children: ReactNode }) {
  return <span className="inline-flex size-9 shrink-0 items-center justify-center rounded-lg bg-kumo-base text-kumo-subtle ring ring-kumo-hairline">{children}</span>;
}

export const nomAppareil = (a: Pick<AppareilResume, "hostname" | "vendor" | "model" | "mac">): string =>
  a.hostname ?? (a.model ? `${a.vendor} ${a.model}` : a.mac);

export const iconeAppareil = (a: Pick<AppareilResume, "model">): Icon => {
  if (/Latitude/.test(a.model)) return LaptopIcon;
  if (/PowerEdge|SYS-/.test(a.model)) return HardDrivesIcon;
  return DesktopTowerIcon;
};

/* ------------------------------------------------------------------------- États */

type Ton = "success" | "error" | "warning" | "neutral";

export const ETATS: Record<EtatAppareil, { libelle: string; ton: Ton; actif?: boolean; explication: string }> = {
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

export function BadgeEtat({ etat }: { etat: EtatAppareil }) {
  const e = ETATS[etat];
  return (
    <Pastille ton={e.ton} actif={e.actif}>
      {e.libelle}
    </Pastille>
  );
}

export const ISSUES: Record<Issue, { libelle: string; ton: Ton; actif?: boolean }> = {
  pending: { libelle: "En attente", ton: "warning" },
  running: { libelle: "En cours", ton: "neutral", actif: true },
  success: { libelle: "Réussie", ton: "success" },
  failed: { libelle: "Échec", ton: "error" },
  cancelled: { libelle: "Annulée", ton: "neutral" },
  closed: { libelle: "Suivi clôturé", ton: "neutral" },
  aborted: { libelle: "Interrompue", ton: "neutral" },
  skipped: { libelle: "Ignorée", ton: "neutral" },
  needs_confirmation: { libelle: "Confirmation requise", ton: "warning" },
};

export const GENRES: Record<GenreOperation, string> = {
  install: "Installation",
  wipe: "Effacement des disques",
  disktest: "Test des disques",
  inventory: "Inventaire du matériel",
  other: "Autre opération",
};

/** « de Debian », « d’Ubuntu ». */
export const de = (nom: string): string => (/^[AEIOUYÉÈ]/i.test(nom) ? `d’${nom}` : `de ${nom}`);

export function BadgeIssue({ issue, libelle }: { issue: Issue; libelle?: string }) {
  const e = ISSUES[issue];
  return (
    <Pastille ton={e.ton} actif={e.actif}>
      {libelle ?? e.libelle}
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
  /** La fenêtre reste ouverte pendant l’envoi, et affiche le refus s’il y en a un. */
  surAction: () => Promise<unknown>;
  children?: ReactNode;
}

export function Confirmation({ ouvert, fermer, titre, texte, action, danger, bloque, surAction, children, retour = "Annuler" }: PropsConfirmation) {
  const [garde] = useState(creerGarde);
  const [etat, setEtat] = useState<{ envoi: boolean; refus?: string }>({ envoi: false });
  // Rouverte, la fenêtre ne garde pas l’ancien refus ; ajusté pendant le rendu, sans effet.
  const [etaitOuvert, setEtaitOuvert] = useState(ouvert);
  if (ouvert !== etaitOuvert) {
    setEtaitOuvert(ouvert);
    if (ouvert) setEtat({ envoi: false });
  }

  const envoyer = () => {
    const envoye = garde(surAction);
    if (!envoye) return;
    setEtat({ envoi: true });
    envoye.then(
      () => {
        setEtat({ envoi: false });
        fermer();
      },
      (erreur: Error) => {
        if (erreur instanceof SessionTerminee) return;
        setEtat({ envoi: false, refus: messageDEchec(erreur) });
      },
    );
  };

  return (
    // Fermer pendant l’envoi laisserait croire que rien n’est parti.
    <LayerDialog.Alert open={ouvert} onOpenChange={(o) => !o && !etat.envoi && fermer()}>
      <LayerDialog.Content>
        <LayerDialog.Title>{titre}</LayerDialog.Title>
        {children ? <LayerDialog.Description>{texte}</LayerDialog.Description> : null}
        <LayerDialog.Body>
          {children ?? <p className="m-0 text-base text-pretty text-kumo-default">{texte}</p>}
          {etat.refus && <p role="alert" className="mt-4 mb-0 text-base text-pretty text-kumo-danger">{etat.refus}</p>}
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel={retour}>
          <LayerDialog.Action {...(danger ? { variant: "destructive" as const } : {})} disabled={(bloque ?? false) || etat.envoi} onClick={envoyer}>
            {action}
          </LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Alert>
  );
}

/**
 * Toute confirmation par saisie passe par ce champ : le mot attendu s’affiche comme un texte
 * qui se copie d’un clic et rend la main au champ. Le champ n’est jamais prérempli.
 */
export function ChampConfirmation({ mot, suite = "pour confirmer", valeur, surSaisie }: { mot: string; suite?: string; valeur: string; surSaisie: (valeur: string) => void }) {
  const champ = useRef<HTMLInputElement>(null);
  const { copie, bouton } = useCopie(mot, champ);

  return (
    <Input
      ref={champ}
      label={
        <span>
          Saisissez{" "}
          <span className="relative inline-block">
            {/* `select-all` : Chrome ne démarre pas toujours une sélection dans un bouton, et le libellé est `select-none`. */}
            <button
              {...bouton}
              title="Copier"
              className={cn(
                "cursor-pointer select-none rounded-xs border-0 bg-transparent p-0 text-left font-mono text-[0.95em] text-kumo-default underline decoration-kumo-line decoration-dotted underline-offset-4 hover:decoration-current focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none",
                copie && "opacity-0",
              )}
            >
              <span data-valeur className="select-all">{mot}</span>
            </button>
            {/* À la place du mot : au-dessus, le corps défilant de la fenêtre le rognerait. */}
            <span role="status" className={copie ? "pointer-events-none absolute inset-0 flex select-none items-center justify-center text-sm whitespace-nowrap text-kumo-default" : "sr-only"}>
              {copie ? "Copié" : ""}
            </span>
          </span>{" "}
          {suite}
        </span>
      }
      value={valeur}
      onChange={(e) => surSaisie(e.target.value)}
      autoComplete="off"
      spellCheck={false}
    />
  );
}
