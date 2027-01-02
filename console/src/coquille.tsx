import { source } from "@donnees";
import { Banner, Breadcrumbs, Button, DropdownMenu, Popover, Sidebar, Switch, cn, useSidebar } from "@cloudflare/kumo";
import {
  BellIcon, BookOpenIcon, CaretUpDownIcon, CheckCircleIcon, ClockCounterClockwiseIcon, DesktopTowerIcon,
  GearSixIcon, HouseIcon, InfoIcon, KeyboardIcon, KeyIcon, LifebuoyIcon, ListIcon, MagnifyingGlassIcon, MonitorIcon, MoonIcon,
  PowerIcon, SignOutIcon, SquaresFourIcon, StackIcon, SunIcon, UserCircleIcon, UserIcon, WarningIcon, WarningOctagonIcon,
} from "@phosphor-icons/react";
import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { AideDemarrage, AideRaccourcis } from "./aide.tsx";
import { afficher, alerter, alertesActives, alertesBloquees, alertesPossibles, reglerAlertes, retenir } from "./annonces.ts";
import { repeter, type Onglet } from "./api/actualisation.ts";
import { ErreurApi, useConnexion } from "./api/client.ts";
import { useLecture } from "./api/lecture.ts";
import type { Moi, Notification } from "./api/types.ts";
import marque from "./assets/marque.svg";
import { iconeAppareil, nomAppareil } from "./composants.tsx";
import { rubriques, useMoi } from "./droits.ts";
import { Mention } from "./mention.tsx";
import { ouvrirRecherche } from "./recherche.tsx";
import { aller, lien, useRoute } from "./route.ts";
import { quand } from "./temps.ts";
import { appliquerTheme, choisirTheme, useChoixTheme, type ChoixTheme } from "./theme.ts";

const DOCUMENTATION = "https://github.com/TWTCloud/twt-deploy/blob/main/README.fr.md";
const PROBLEMES = "https://github.com/TWTCloud/twt-deploy/issues";
const NOUVEL_ONGLET = { target: "_blank", rel: "noopener noreferrer" } as const;

/* ------------------------------------------------------------------ Menu latéral */

function MenuLateral() {
  const { chemin, segments } = useRoute();
  const { isMobile, setOpenMobile, state, toggleSidebar } = useSidebar();
  const permises = rubriques(useMoi());
  const dansSystemes = segments[0] === "systemes";
  const entreeSystemes = permises.images ? "/systemes" : "/systemes/modeles";
  const [systemesOuvert, setSystemesOuvert] = useState(dansSystemes);
  const reduit = state === "collapsed" && !isMobile;

  // En arrivant dans « Systèmes », la rubrique s’ouvre ; ajusté pendant le rendu, sans effet.
  const [etaitDansSystemes, setEtaitDansSystemes] = useState(dansSystemes);
  if (dansSystemes !== etaitDansSystemes) {
    setEtaitDansSystemes(dansSystemes);
    if (dansSystemes) setSystemesOuvert(true);
  }

  // Sur téléphone, le menu se referme quand on change de page : l’adresse change hors de React.
  useEffect(() => {
    const fermer = () => setOpenMobile(false);
    window.addEventListener("hashchange", fermer);
    return () => window.removeEventListener("hashchange", fermer);
  }, [setOpenMobile]);

  // Le raccourci vaut partout dans la page, hors de tout composant.
  useEffect(() => {
    const basculer = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "b") {
        e.preventDefault();
        toggleSidebar();
      }
    };
    window.addEventListener("keydown", basculer);
    return () => window.removeEventListener("keydown", basculer);
  }, [toggleSidebar]);

  return (
    <Sidebar aria-label="Menu principal">
      <Sidebar.Header>
        <a href={lien("/")} aria-label="TWT Deploy, accueil" className="flex min-w-0 items-center gap-2.5 rounded-lg px-1.5 py-1 text-kumo-default no-underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
          <img src={marque} alt="" className="size-6 shrink-0" />
          <span className="truncate text-[15px] font-semibold tracking-[-0.01em] transition-opacity duration-(--sidebar-animation-duration) group-data-[state=collapsed]/sidebar:opacity-0">TWT Deploy</span>
        </a>
        {isMobile && <Sidebar.Close aria-label="Fermer le menu" className="ml-auto" />}
      </Sidebar.Header>
      <Sidebar.Content>
        <Sidebar.Group>
          <Sidebar.Menu>
            <Sidebar.MenuButton
              icon={MagnifyingGlassIcon}
              tooltip="Recherche rapide"
              onClick={ouvrirRecherche}
              className="mb-3 ring ring-kumo-line transition-[margin] duration-(--sidebar-animation-duration) group-data-[state=collapsed]/sidebar:mb-0 group-data-[state=collapsed]/sidebar:ring-transparent"
            >
              <span className="flex-1 truncate font-normal text-kumo-subtle">Recherche rapide</span>
              <span className="text-xs font-normal text-kumo-subtle">⌘K</span>
            </Sidebar.MenuButton>
            {permises.accueil && (
              <Sidebar.MenuButton icon={HouseIcon} tooltip="Accueil" href={lien("/")} active={chemin === "/"}>
                Accueil
              </Sidebar.MenuButton>
            )}
            {permises.appareils && (
              <Sidebar.MenuButton icon={DesktopTowerIcon} tooltip="Appareils" href={lien("/appareils")} active={segments[0] === "appareils"}>
                Appareils
              </Sidebar.MenuButton>
            )}
            {permises.applications && (
              <Sidebar.MenuButton icon={SquaresFourIcon} tooltip="Applications" href={lien("/applications")} active={segments[0] === "applications"}>
                Applications
              </Sidebar.MenuButton>
            )}
            {permises.activite && (
              <Sidebar.MenuButton icon={ClockCounterClockwiseIcon} tooltip="Activité" href={lien("/activite")} active={segments[0] === "activite"}>
                Activité
              </Sidebar.MenuButton>
            )}
          </Sidebar.Menu>
        </Sidebar.Group>
        {(permises.images || permises.modeles || permises.reglages) && (
          <Sidebar.Group>
            <Sidebar.GroupLabel>Serveur</Sidebar.GroupLabel>
            <Sidebar.Menu>
              {(permises.images || permises.modeles) && (
                <Sidebar.Collapsible open={systemesOuvert} onOpenChange={setSystemesOuvert}>
                  <Sidebar.CollapsibleTrigger
                    render={
                      <Sidebar.MenuButton
                        icon={StackIcon}
                        tooltip="Systèmes"
                        active={dansSystemes && (reduit || !systemesOuvert)}
                        onClick={() => {
                          if (reduit || !systemesOuvert) aller(entreeSystemes);
                        }}
                      >
                        Systèmes
                        <Sidebar.MenuChevron />
                      </Sidebar.MenuButton>
                    }
                  />
                  <Sidebar.CollapsibleContent>
                    <Sidebar.MenuSub>
                      {permises.images && (
                        <>
                          <Sidebar.MenuSubButton href={lien("/systemes")} active={chemin === "/systemes"}>
                            Sur ce serveur
                          </Sidebar.MenuSubButton>
                          <Sidebar.MenuSubButton href={lien("/systemes/catalogue")} active={chemin === "/systemes/catalogue"}>
                            Catalogue
                          </Sidebar.MenuSubButton>
                        </>
                      )}
                      {permises.modeles && (
                        <Sidebar.MenuSubButton href={lien("/systemes/modeles")} active={segments[1] === "modeles"}>
                          Modèles d’installation
                        </Sidebar.MenuSubButton>
                      )}
                    </Sidebar.MenuSub>
                  </Sidebar.CollapsibleContent>
                </Sidebar.Collapsible>
              )}
              {permises.reglages && (
                <Sidebar.MenuButton icon={GearSixIcon} tooltip="Réglages" href={lien("/reglages")} active={segments[0] === "reglages"}>
                  Réglages
                </Sidebar.MenuButton>
              )}
            </Sidebar.Menu>
          </Sidebar.Group>
        )}
      </Sidebar.Content>
      {!isMobile && (
        <Sidebar.Footer>
          <Sidebar.Trigger aria-label={reduit ? "Ouvrir le menu" : "Réduire le menu"} />
        </Sidebar.Footer>
      )}
    </Sidebar>
  );
}

/* ------------------------------------------------------------------ Barre du haut */

// Sans prototype : une adresse comme « #/constructor » n’a pas de titre.
export const TITRES: Record<string, string> = Object.assign(Object.create(null) as Record<string, string>, {
  appareils: "Appareils", applications: "Applications", activite: "Activité", systemes: "Systèmes", catalogue: "Catalogue", modeles: "Modèles d’installation",
  reglages: "Réglages", compte: "Mon compte", suivi: "Suivi de l’installation", installer: "Installer un système", serveur: "Serveur",
});

/** Le nom vient de la fiche ; la liste ne sert qu’à passer d’un appareil à l’autre. */
function FilAppareil({ id, suivi }: { id: string; suivi: boolean }) {
  const lire = useCallback(() => source.fiche(id), [id]);
  const { donnees: courant, erreur } = useLecture(lire);
  const appareils = useLecture(source.appareils).donnees ?? [];
  const nom = courant ? nomAppareil(courant) : erreur instanceof ErreurApi && erreur.statut === 404 ? "Introuvable" : "Appareil";
  return (
    <Breadcrumbs>
      <span className="contents max-md:hidden">
        <Breadcrumbs.Link href={lien("/appareils")}>Appareils</Breadcrumbs.Link>
        <Breadcrumbs.Separator />
      </span>
      <span className="flex min-w-0 items-center gap-0.5">
        {suivi ? (
          <Breadcrumbs.Link href={lien(`/appareils/${id}`)}>{nom}</Breadcrumbs.Link>
        ) : (
          <Breadcrumbs.Current>{nom}</Breadcrumbs.Current>
        )}
        <DropdownMenu>
          <DropdownMenu.Trigger render={<Button variant="ghost" size="xs" shape="square" icon={CaretUpDownIcon} aria-label="Changer d’appareil" />} />
          <DropdownMenu.Content align="start" className="max-h-96 min-w-60 overflow-y-auto">
            {appareils.map((a) => (
              <DropdownMenu.Item key={a.id} icon={iconeAppareil(a)} selected={a.id === id} onClick={() => aller(`/appareils/${a.id}`)}>
                {nomAppareil(a)}
              </DropdownMenu.Item>
            ))}
          </DropdownMenu.Content>
        </DropdownMenu>
      </span>
      {suivi && (
        <span className="contents max-md:hidden">
          <Breadcrumbs.Separator />
          <Breadcrumbs.Current>Suivi</Breadcrumbs.Current>
        </span>
      )}
    </Breadcrumbs>
  );
}

function FilApplication({ id }: { id: string }) {
  const lire = useCallback(() => source.application(id), [id]);
  const { donnees: app, erreur } = useLecture(lire);
  return (
    <Breadcrumbs>
      <span className="contents max-md:hidden">
        <Breadcrumbs.Link href={lien("/applications")}>Applications</Breadcrumbs.Link>
        <Breadcrumbs.Separator />
      </span>
      <Breadcrumbs.Current>{app ? `${app.name} sur ${app.host.name}` : erreur instanceof ErreurApi && erreur.statut === 404 ? "Introuvable" : "Application"}</Breadcrumbs.Current>
    </Breadcrumbs>
  );
}

function FilAriane() {
  const { segments } = useRoute();

  if (segments.length === 0) return <span className="text-sm font-medium text-kumo-default">Accueil</span>;

  if (segments[0] === "appareils" && segments[1]) return <FilAppareil key={segments[1]} id={segments[1]} suivi={segments[2] === "suivi" || segments[2] === "operation"} />;

  if (segments[0] === "applications" && segments[1]) return <FilApplication key={segments[1]} id={segments[1]} />;

  const [racine = "", sous] = segments;
  const feuille = sous && TITRES[sous];
  return (
    <Breadcrumbs>
      {feuille ? (
        <>
          <span className="contents max-md:hidden">
            <Breadcrumbs.Link href={lien(`/${racine}`)}>{TITRES[racine] ?? racine}</Breadcrumbs.Link>
            <Breadcrumbs.Separator />
          </span>
          <Breadcrumbs.Current>{feuille}</Breadcrumbs.Current>
        </>
      ) : (
        <Breadcrumbs.Current>{TITRES[racine] ?? "Page introuvable"}</Breadcrumbs.Current>
      )}
    </Breadcrumbs>
  );
}

const TON_NOTIFICATION: Record<Notification["tone"], ReactNode> = {
  error: <WarningOctagonIcon size={16} weight="fill" className="text-kumo-danger" />,
  success: <CheckCircleIcon size={16} weight="fill" className="text-kumo-success" />,
  info: <InfoIcon size={16} className="text-kumo-subtle" />,
};

/** Pour être alerté pendant que l’onglet est caché, il faut continuer à lire. */
const TOUJOURS: Onglet = { hidden: false, addEventListener() {}, removeEventListener() {} };

function Notifications({ moi }: { moi: Moi }) {
  const compte = String(moi.id ?? "externe");
  const [alertes, setAlertes] = useState(() => alertesActives(compte));
  const { donnees, erreur } = useLecture(source.notifications, 15_000, alertes ? TOUJOURS : document);
  const [ouvert, setOuvert] = useState(false);
  const attente = useRef<Notification[]>([]);
  const montrer = useEffectEvent(() => {
    if (document.hidden) return;
    if (!ouvert) afficher(attente.current);
    attente.current = [];
  });
  const recevoir = useEffectEvent((arrivees: Notification[]) => {
    const nouvelles = retenir(compte, arrivees);
    if (!nouvelles.length) return;
    if (document.hidden && alertes) alerter(nouvelles);
    attente.current.push(...nouvelles);
    montrer();
  });
  // Les messages, le stockage et les alertes du navigateur sont hors de React : ils suivent chaque lecture.
  useEffect(() => {
    if (donnees) recevoir(donnees);
  }, [donnees]);
  // Ce qui est arrivé pendant que l’onglet était caché s’affiche au retour ; seul le navigateur annonce ce retour.
  useEffect(() => {
    const surRetour = () => montrer();
    document.addEventListener("visibilitychange", surRetour);
    return () => document.removeEventListener("visibilitychange", surRetour);
  }, []);
  const chercheMisesAJour = moi.sections.includes("updates");
  // Le serveur n’a pas d’horloge pour cette recherche : c’est une console ouverte qui la déclenche.
  useEffect(() => {
    if (!chercheMisesAJour) return;
    const chercher = () => void source.verifierMisesAJour().catch(() => {});
    chercher();
    return repeter(chercher, 15 * 60_000, document);
  }, [chercheMisesAJour]);
  // Le choix « lu » vit dans le stockage du navigateur : ce compteur redessine après l’avoir changé.
  const [, redessiner] = useState(0);
  const notifications = donnees ?? [];
  const lues = new Set(source.lues.lire());
  const nonLues = notifications.filter((n) => !lues.has(n.key)).length;
  const marquer = (cles: string[]) => {
    source.lues.marquer(cles);
    redessiner((n) => n + 1);
  };

  return (
    <Popover open={ouvert} onOpenChange={setOuvert}>
      <Popover.Trigger
        render={
          <Button variant="ghost" shape="square" aria-label={nonLues ? `Notifications, ${nonLues} non lues` : "Notifications"} className="relative">
            <BellIcon size={18} />
            {nonLues > 0 && <span className="absolute top-2 right-2 size-2 rounded-full bg-kumo-danger ring-2 ring-kumo-base" />}
          </Button>
        }
      />
      <Popover.Content align="end" className="w-[360px] max-w-[calc(100vw-24px)] p-0!">
        <div className="flex h-11 items-center justify-between border-b border-kumo-hairline pr-2 pl-4">
          <Popover.Title className="text-sm font-medium">Notifications</Popover.Title>
          <Button variant="ghost" size="xs" disabled={nonLues === 0} onClick={() => marquer(notifications.map((n) => n.key))}>
            Tout marquer comme lu
          </Button>
        </div>
        {notifications.length === 0 ? (
          <p className="m-0 px-4 py-8 text-center text-sm text-kumo-subtle">{erreur && !donnees ? "Les notifications ne sont pas disponibles pour le moment." : "Rien à signaler pour le moment."}</p>
        ) : (
          <ul className="m-0 list-none p-1">
            {notifications.map((n) => {
              const lue = lues.has(n.key);
              return (
                <li key={n.key}>
                  <a
                    href={lien(n.app)}
                    onClick={() => {
                      marquer([n.key]);
                      setOuvert(false);
                    }}
                    className="flex gap-3 rounded-lg px-3 py-2.5 text-kumo-default no-underline hover:bg-kumo-tint focus-visible:bg-kumo-tint focus-visible:outline-none"
                  >
                    <span className="mt-0.5 shrink-0">{TON_NOTIFICATION[n.tone]}</span>
                    <span className="min-w-0 flex-1">
                      <span className={cn("block text-sm", !lue && "font-medium")}>{n.title}</span>
                      <span className="block text-sm text-kumo-subtle">{n.detail}</span>
                      {n.at !== null && <span className="mt-0.5 block text-xs text-kumo-subtle">{quand(n.at)}</span>}
                    </span>
                    {!lue && <span className="mt-1.5 size-2 shrink-0 rounded-full bg-kumo-danger" aria-label="Non lue" />}
                  </a>
                </li>
              );
            })}
          </ul>
        )}
        {alertesPossibles() && (
          <div className="border-t border-kumo-hairline px-4 py-3">
            {alertesBloquees()
              ? <p className="m-0 text-sm text-kumo-subtle">Les alertes du navigateur sont bloquées dans les réglages du site.</p>
              : <Switch label="M’alerter quand cet onglet est caché" checked={alertes} onCheckedChange={(v) => void reglerAlertes(compte, v).then(() => setAlertes(alertesActives(compte)))} />}
          </div>
        )}
      </Popover.Content>
    </Popover>
  );
}

const THEMES: { valeur: ChoixTheme; libelle: string; icone: typeof SunIcon }[] = [
  { valeur: "systeme", libelle: "Comme l’ordinateur", icone: MonitorIcon },
  { valeur: "clair", libelle: "Clair", icone: SunIcon },
  { valeur: "sombre", libelle: "Sombre", icone: MoonIcon },
];

/** Un lien de menu ne le ferme pas par défaut : son calque resterait devant la page « Mon compte ». */
export function LiensCompte({ moi }: { moi: Moi | undefined }) {
  return (
    <>
      <DropdownMenu.LinkItem href={lien("/compte")} icon={UserIcon} closeOnClick>Mon profil</DropdownMenu.LinkItem>
      {moi?.id !== null && <DropdownMenu.LinkItem href={lien("/compte/jetons")} icon={KeyIcon} closeOnClick>Mes jetons d’accès (API)</DropdownMenu.LinkItem>}
    </>
  );
}

function MenuCompte({ moi }: { moi: Moi | undefined }) {
  const theme = useChoixTheme(useRoute().parametres);
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="ghost" shape="square" aria-label="Mon compte"><UserCircleIcon size={20} /></Button>} />
      <DropdownMenu.Content className="min-w-60">
        {moi && (
          <>
            <div className="px-2 pt-1.5 pb-2">
              <div className="text-sm font-medium text-kumo-default">{moi.username}</div>
              <div className="text-xs text-kumo-subtle">{moi.admin ? "Administrateur" : "Accès personnalisé"}</div>
            </div>
            <DropdownMenu.Separator />
          </>
        )}
        <LiensCompte moi={moi} />
        <DropdownMenu.Separator />
        <DropdownMenu.Group>
          <DropdownMenu.Label>Apparence</DropdownMenu.Label>
          {THEMES.map((t) => (
            <DropdownMenu.Item key={t.valeur} icon={t.icone} selected={theme === t.valeur} closeOnClick={false} onClick={() => choisirTheme(t.valeur)}>
              {t.libelle}
            </DropdownMenu.Item>
          ))}
        </DropdownMenu.Group>
        {!moi?.sign_in.external && (
          <>
            <DropdownMenu.Separator />
            <DropdownMenu.Item icon={SignOutIcon} onClick={() => source.deconnecter()}>
              Se déconnecter
            </DropdownMenu.Item>
          </>
        )}
      </DropdownMenu.Content>
    </DropdownMenu>
  );
}

function MenuAide() {
  const [fenetre, setFenetre] = useState<"demarrage" | "raccourcis" | null>(null);
  return (
    <>
      <DropdownMenu>
        <DropdownMenu.Trigger
          render={
            <Button variant="ghost" aria-label="Aide" className="max-sm:px-2.5">
              <LifebuoyIcon size={18} />
              <span className="max-sm:hidden">Aide</span>
            </Button>
          }
        />
        <DropdownMenu.Content className="min-w-64">
          <DropdownMenu.Item icon={PowerIcon} onClick={() => setFenetre("demarrage")}>Démarrer un appareil par le réseau</DropdownMenu.Item>
          <DropdownMenu.LinkItem icon={BookOpenIcon} href={DOCUMENTATION} {...NOUVEL_ONGLET}>Documentation</DropdownMenu.LinkItem>
          <DropdownMenu.Item icon={KeyboardIcon} onClick={() => setFenetre("raccourcis")}>Raccourcis clavier</DropdownMenu.Item>
        </DropdownMenu.Content>
      </DropdownMenu>
      <AideDemarrage ouvert={fenetre === "demarrage"} fermer={() => setFenetre(null)} />
      <AideRaccourcis ouvert={fenetre === "raccourcis"} fermer={() => setFenetre(null)} />
    </>
  );
}

function BarreHaut({ moi }: { moi: Moi | undefined }) {
  const { isMobile, setOpenMobile } = useSidebar();
  return (
    <div className="flex h-[58px] shrink-0 items-center gap-2 border-b border-kumo-hairline bg-kumo-base pr-3 pl-4 md:pr-5 md:pl-8">
      {isMobile && (
        <Button variant="ghost" shape="square" aria-label="Ouvrir le menu" className="-ml-2" onClick={() => setOpenMobile(true)}>
          <ListIcon size={18} />
        </Button>
      )}
      <div className="min-w-0 flex-1 overflow-hidden">
        <FilAriane />
      </div>
      {isMobile && (
        <Button variant="ghost" shape="square" aria-label="Recherche rapide" onClick={ouvrirRecherche}>
          <MagnifyingGlassIcon size={18} />
        </Button>
      )}
      <MenuAide />
      {moi && <Notifications key={moi.id} moi={moi} />}
      <MenuCompte moi={moi} />
    </div>
  );
}

/* ------------------------------------------------------------------ Pied de page */

export function PiedDePage({ version, code }: { version: string | null | undefined; code: string | undefined }) {
  const classe = "text-sm text-kumo-subtle no-underline hover:text-kumo-default hover:underline";
  return (
    <footer className="mt-auto flex min-h-12 shrink-0 flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-2 md:px-8">
      <a className={classe} href={DOCUMENTATION} {...NOUVEL_ONGLET}>Documentation</a>
      <span aria-hidden="true" className="h-3.5 w-px bg-kumo-line" />
      <a className={classe} href={PROBLEMES} {...NOUVEL_ONGLET}>Signaler un problème</a>
      {version && (
        <>
          <span aria-hidden="true" className="h-3.5 w-px bg-kumo-line max-sm:hidden" />
          <a className={classe} href={lien("/reglages/mises-a-jour")}>TWT Deploy {version}</a>
        </>
      )}
      {code && (
        <>
          <span aria-hidden="true" className="h-3.5 w-px bg-kumo-line max-sm:hidden" />
          <a className={classe} href={code} {...NOUVEL_ONGLET}>Code source</a>
        </>
      )}
      <span aria-hidden="true" className="h-3.5 w-px bg-kumo-line max-sm:hidden" />
      <Mention />
      {source.Commandes && <source.Commandes />}
    </footer>
  );
}

/* ---------------------------------------------------------------------- Coquille */

export function useTheme() {
  const theme = useChoixTheme(useRoute().parametres);

  // Le thème se pose sur <html> et suit le réglage de l’ordinateur : deux choses hors de React.
  useEffect(() => {
    const preference = window.matchMedia("(prefers-color-scheme: dark)");
    const appliquer = () => appliquerTheme(theme);
    appliquer();
    preference.addEventListener("change", appliquer);
    return () => preference.removeEventListener("change", appliquer);
  }, [theme]);
}

/** Une coupure du serveur : la seule bannière de la coquille, hors du défilement pour rester visible. */
function BanniereCoupure() {
  const connexion = useConnexion();
  return (
    <div role="status">
      {connexion === "coupee" && (
        <div className="px-4 pt-3 md:px-8">
          <Banner variant="alert" icon={<WarningIcon size={18} />} title="Le serveur redémarre" description="La page reprendra toute seule dès qu’il répondra." />
        </div>
      )}
    </div>
  );
}

export function Coquille({ children }: { children: ReactNode }) {
  const { chemin, parametres } = useRoute();
  const moi = useMoi();
  useTheme();

  // Une nouvelle page commence en haut : on agit sur le défilement du DOM. Avant les effets de la page, qui peuvent
  // ensuite la faire défiler jusqu’à la section demandée.
  useLayoutEffect(() => {
    document.getElementById("contenu")?.scrollTo({ top: 0 });
  }, [chemin]);

  return (
    <Sidebar.Provider defaultOpen={parametres.get("menu") !== "reduit"} collapsible="icon" className="h-dvh min-h-0!">
      <a href="#contenu" onClick={(e) => { e.preventDefault(); document.getElementById("contenu")?.focus(); }} className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:rounded-lg focus:bg-kumo-base focus:px-3 focus:py-2 focus:text-sm focus:ring-2 focus:ring-kumo-brand">
        Aller au contenu
      </a>
      <MenuLateral />
      <div className="flex min-w-0 flex-1 flex-col">
        <BarreHaut moi={moi} />
        <BanniereCoupure />
        <main id="contenu" tabIndex={-1} className="relative flex min-h-0 flex-1 flex-col overflow-x-clip overflow-y-auto outline-none">
          {children}
          <PiedDePage version={moi?.version} code={moi?.source} />
        </main>
      </div>
    </Sidebar.Provider>
  );
}
