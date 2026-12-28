import { Breadcrumbs, Button, DropdownMenu, Popover, Sidebar, Tooltip, cn, useSidebar } from "@cloudflare/kumo";
import {
  BellIcon, BookOpenIcon, CaretUpDownIcon, CheckCircleIcon, ClockCounterClockwiseIcon, DesktopTowerIcon, FlaskIcon,
  GearSixIcon, HouseIcon, InfoIcon, KeyboardIcon, KeyIcon, LifebuoyIcon, ListIcon, MagnifyingGlassIcon, MonitorIcon, MoonIcon,
  PowerIcon, SignOutIcon, StackIcon, SunIcon, UserCircleIcon, UserIcon, WarningOctagonIcon,
} from "@phosphor-icons/react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import marque from "./assets/marque.svg";
import { Touche, iconeAppareil } from "./composants.tsx";
import { annoncer, changerParc, modifier, nomAppareil, useMaquette, type ChoixTheme, type Parc } from "./magasin.ts";
import { AideDemarrage, AideRaccourcis } from "./aide.tsx";
import { aller, lien, useRoute } from "./route.ts";

export const ouvrirRecherche = () => modifier({ rechercheOuverte: true });

/* ------------------------------------------------------------------ Menu latéral */

function MenuLateral() {
  const { chemin, segments } = useRoute();
  const { isMobile, setOpenMobile, state, toggleSidebar } = useSidebar();
  const dansSystemes = segments[0] === "systemes";
  const [systemesOuvert, setSystemesOuvert] = useState(dansSystemes);
  const reduit = state === "collapsed" && !isMobile;

  useEffect(() => {
    if (dansSystemes) setSystemesOuvert(true);
  }, [dansSystemes]);

  // Sur téléphone, le menu se referme quand on change de page.
  const fermerMobile = useRef(setOpenMobile);
  fermerMobile.current = setOpenMobile;
  useEffect(() => fermerMobile.current(false), [chemin]);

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
            <Sidebar.MenuButton icon={HouseIcon} tooltip="Accueil" href={lien("/")} active={chemin === "/"}>
              Accueil
            </Sidebar.MenuButton>
            <Sidebar.MenuButton icon={DesktopTowerIcon} tooltip="Appareils" href={lien("/appareils")} active={segments[0] === "appareils"}>
              Appareils
            </Sidebar.MenuButton>
            <Sidebar.MenuButton icon={ClockCounterClockwiseIcon} tooltip="Activité" href={lien("/activite")} active={segments[0] === "activite"}>
              Activité
            </Sidebar.MenuButton>
          </Sidebar.Menu>
        </Sidebar.Group>
        <Sidebar.Group>
          <Sidebar.GroupLabel>Serveur</Sidebar.GroupLabel>
          <Sidebar.Menu>
            <Sidebar.Collapsible open={systemesOuvert} onOpenChange={setSystemesOuvert}>
              <Sidebar.CollapsibleTrigger
                render={
                  <Sidebar.MenuButton
                    icon={StackIcon}
                    tooltip="Systèmes"
                    active={dansSystemes && (reduit || !systemesOuvert)}
                    onClick={() => {
                      if (reduit || !systemesOuvert) aller("/systemes");
                    }}
                  >
                    Systèmes
                    <Sidebar.MenuChevron />
                  </Sidebar.MenuButton>
                }
              />
              <Sidebar.CollapsibleContent>
                <Sidebar.MenuSub>
                  <Sidebar.MenuSubButton href={lien("/systemes")} active={chemin === "/systemes"}>
                    Sur ce serveur
                  </Sidebar.MenuSubButton>
                  <Sidebar.MenuSubButton href={lien("/systemes/catalogue")} active={chemin === "/systemes/catalogue"}>
                    Catalogue
                  </Sidebar.MenuSubButton>
                  <Sidebar.MenuSubButton href={lien("/systemes/modeles")} active={segments[1] === "modeles"}>
                    Modèles d’installation
                  </Sidebar.MenuSubButton>
                </Sidebar.MenuSub>
              </Sidebar.CollapsibleContent>
            </Sidebar.Collapsible>
            <Sidebar.MenuButton icon={GearSixIcon} tooltip="Réglages" href={lien("/reglages")} active={segments[0] === "reglages"}>
              Réglages
            </Sidebar.MenuButton>
          </Sidebar.Menu>
        </Sidebar.Group>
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

const TITRES: Record<string, string> = {
  appareils: "Appareils", activite: "Activité", systemes: "Systèmes", catalogue: "Catalogue", modeles: "Modèles d’installation",
  reglages: "Réglages", compte: "Mon compte", suivi: "Suivi de l’installation",
};

function FilAriane() {
  const { segments } = useRoute();
  const { appareils, modeles } = useMaquette();

  if (segments.length === 0) return <span className="text-sm font-medium text-kumo-default">Accueil</span>;

  if (segments[0] === "appareils" && segments[1]) {
    const courant = appareils.find((a) => a.id === segments[1]);
    const suivi = segments[2] === "suivi" || segments[2] === "operation";
    return (
      <Breadcrumbs>
        <span className="contents max-md:hidden">
          <Breadcrumbs.Link href={lien("/appareils")}>Appareils</Breadcrumbs.Link>
          <Breadcrumbs.Separator />
        </span>
        <span className="flex min-w-0 items-center gap-0.5">
          {suivi ? (
            <Breadcrumbs.Link href={lien(`/appareils/${segments[1]}`)}>{courant ? nomAppareil(courant) : "Introuvable"}</Breadcrumbs.Link>
          ) : (
            <Breadcrumbs.Current>{courant ? nomAppareil(courant) : "Introuvable"}</Breadcrumbs.Current>
          )}
          <DropdownMenu>
            <DropdownMenu.Trigger render={<Button variant="ghost" size="xs" shape="square" icon={CaretUpDownIcon} aria-label="Changer d’appareil" />} />
            <DropdownMenu.Content align="start" className="max-h-96 min-w-60 overflow-y-auto">
              {appareils.map((a) => (
                <DropdownMenu.Item key={a.id} icon={iconeAppareil(a)} selected={a.id === segments[1]} onClick={() => aller(`/appareils/${a.id}`)}>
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

  if (segments[1] === "modeles" && segments[2])
    return (
      <Breadcrumbs>
        <span className="contents max-md:hidden">
          <Breadcrumbs.Link href={lien("/systemes/modeles")}>Modèles d’installation</Breadcrumbs.Link>
          <Breadcrumbs.Separator />
        </span>
        <Breadcrumbs.Current>{modeles.find((m) => m.id === segments[2])?.nom ?? "Introuvable"}</Breadcrumbs.Current>
      </Breadcrumbs>
    );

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

const TON_NOTIFICATION = {
  echec: <WarningOctagonIcon size={16} weight="fill" className="text-kumo-danger" />,
  reussite: <CheckCircleIcon size={16} weight="fill" className="text-kumo-success" />,
  info: <InfoIcon size={16} className="text-kumo-subtle" />,
};

function Notifications() {
  const { notifications } = useMaquette();
  const [ouvert, setOuvert] = useState(false);
  const nonLues = notifications.filter((n) => !n.lue).length;
  const marquer = (id?: string) => modifier((e) => ({ notifications: e.notifications.map((n) => (!id || n.id === id ? { ...n, lue: true } : n)) }));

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
          <Button variant="ghost" size="xs" disabled={nonLues === 0} onClick={() => marquer()}>
            Tout marquer comme lu
          </Button>
        </div>
        {notifications.length === 0 ? (
          <p className="m-0 px-4 py-8 text-center text-sm text-kumo-subtle">Rien à signaler pour le moment.</p>
        ) : (
          <ul className="m-0 list-none p-1">
            {notifications.map((n) => (
              <li key={n.id}>
                <a
                  href={lien(n.lien)}
                  onClick={() => {
                    marquer(n.id);
                    setOuvert(false);
                  }}
                  className="flex gap-3 rounded-lg px-3 py-2.5 text-kumo-default no-underline hover:bg-kumo-tint focus-visible:bg-kumo-tint focus-visible:outline-none"
                >
                  <span className="mt-0.5 shrink-0">{TON_NOTIFICATION[n.ton]}</span>
                  <span className="min-w-0 flex-1">
                    <span className={cn("block text-sm", !n.lue && "font-medium")}>{n.titre}</span>
                    <span className="block text-sm text-kumo-subtle">{n.texte}</span>
                    <span className="mt-0.5 block text-xs text-kumo-subtle">{n.quand}</span>
                  </span>
                  {!n.lue && <span className="mt-1.5 size-2 shrink-0 rounded-full bg-kumo-danger" aria-label="Non lue" />}
                </a>
              </li>
            ))}
          </ul>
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

function MenuCompte() {
  const { theme } = useMaquette();
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="ghost" shape="square" aria-label="Mon compte"><UserCircleIcon size={20} /></Button>} />
      <DropdownMenu.Content className="min-w-60">
        <div className="px-2 pt-1.5 pb-2">
          <div className="text-sm font-medium text-kumo-default">admin</div>
          <div className="text-xs text-kumo-subtle">Administrateur</div>
        </div>
        <DropdownMenu.Separator />
        <DropdownMenu.LinkItem href={lien("/compte")} icon={UserIcon}>Mon profil</DropdownMenu.LinkItem>
        <DropdownMenu.LinkItem href={lien("/compte/jetons")} icon={KeyIcon}>Mes jetons d’accès (API)</DropdownMenu.LinkItem>
        <DropdownMenu.Separator />
        <DropdownMenu.Group>
          <DropdownMenu.Label>Apparence</DropdownMenu.Label>
          {THEMES.map((t) => (
            <DropdownMenu.Item key={t.valeur} icon={t.icone} selected={theme === t.valeur} closeOnClick={false} onClick={() => choisirTheme(t.valeur)}>
              {t.libelle}
            </DropdownMenu.Item>
          ))}
        </DropdownMenu.Group>
        <DropdownMenu.Separator />
        <DropdownMenu.Item icon={SignOutIcon} onClick={() => aller("/connexion")}>
          Se déconnecter
        </DropdownMenu.Item>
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
          <DropdownMenu.Item icon={BookOpenIcon} onClick={() => annoncer("Maquette", "La documentation s’ouvrirait dans un nouvel onglet.", "info")}>Documentation</DropdownMenu.Item>
          <DropdownMenu.Item icon={KeyboardIcon} onClick={() => setFenetre("raccourcis")}>Raccourcis clavier</DropdownMenu.Item>
        </DropdownMenu.Content>
      </DropdownMenu>
      <AideDemarrage ouvert={fenetre === "demarrage"} fermer={() => setFenetre(null)} />
      <AideRaccourcis ouvert={fenetre === "raccourcis"} fermer={() => setFenetre(null)} />
    </>
  );
}

function BarreHaut() {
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
      <Notifications />
      <MenuCompte />
    </div>
  );
}

/* ------------------------------------------------------------------ Pied de page */

const PARCS: { valeur: Parc; libelle: string }[] = [
  { valeur: "exemple", libelle: "Parc d’exemple" },
  { valeur: "vide", libelle: "Aucun appareil" },
];

function PiedDePage() {
  const { parc, traitementArrete } = useMaquette();
  const classe = "text-sm text-kumo-subtle no-underline hover:text-kumo-default hover:underline";
  return (
    <footer className="mt-auto flex min-h-12 shrink-0 flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-2 md:px-8">
      <a className={classe} href={lien("/")} onClick={(e) => { e.preventDefault(); annoncer("Maquette", "La documentation s’ouvrirait dans un nouvel onglet.", "info"); }}>Documentation</a>
      <span aria-hidden="true" className="h-3.5 w-px bg-kumo-line" />
      <a className={classe} href={lien("/")} onClick={(e) => { e.preventDefault(); annoncer("Maquette", "Le suivi des problèmes s’ouvrirait dans un nouvel onglet.", "info"); }}>Signaler un problème</a>
      <span aria-hidden="true" className="h-3.5 w-px bg-kumo-line max-sm:hidden" />
      <a className={classe} href={lien("/reglages/mises-a-jour")}>Version 0.1.0 bêta 49</a>
      <div className="ml-auto">
        <DropdownMenu>
          <Tooltip
            content="Cette commande n’existe que dans la maquette"
            render={
              <DropdownMenu.Trigger
                render={
                  <button type="button" className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-dashed border-kumo-line px-2 text-xs text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
                    <FlaskIcon size={13} />
                    Maquette : {PARCS.find((p) => p.valeur === parc)?.libelle.toLowerCase()}
                  </button>
                }
              />
            }
          />
          <DropdownMenu.Content className="min-w-64">
            <DropdownMenu.Group>
              <DropdownMenu.Label>Situation à montrer</DropdownMenu.Label>
              {PARCS.map((p) => (
                <DropdownMenu.Item key={p.valeur} selected={parc === p.valeur} onClick={() => { changerParc(p.valeur); aller("/"); }}>
                  {p.libelle}
                </DropdownMenu.Item>
              ))}
              <DropdownMenu.Item onClick={() => aller("/init/code")}>Premier démarrage</DropdownMenu.Item>
              <DropdownMenu.Item onClick={() => aller("/connexion")}>Connexion</DropdownMenu.Item>
            </DropdownMenu.Group>
            <DropdownMenu.Separator />
            <DropdownMenu.CheckboxItem checked={traitementArrete} onCheckedChange={(v) => modifier({ traitementArrete: v })}>
              Service de traitement arrêté
            </DropdownMenu.CheckboxItem>
          </DropdownMenu.Content>
        </DropdownMenu>
      </div>
    </footer>
  );
}

/* ------------------------------------------------------------------------- Thème */

const CLE_THEME = "pxe-maquette-theme";

export function choisirTheme(theme: ChoixTheme) {
  try {
    localStorage.setItem(CLE_THEME, theme);
  } catch {
    /* Le choix vaut alors pour cette visite seulement. */
  }
  modifier({ theme });
}

/** Applique le thème à la page. `?mode=` dans l'ancre l'emporte sur le choix enregistré. */
export function useTheme() {
  const { parametres } = useRoute();
  const { theme } = useMaquette();
  const mode = parametres.get("mode");

  useEffect(() => {
    if (mode === "clair" || mode === "sombre") {
      modifier({ theme: mode });
      return;
    }
    try {
      const garde = localStorage.getItem(CLE_THEME);
      if (garde === "clair" || garde === "sombre") modifier({ theme: garde });
    } catch {
      /* Pas de choix enregistré : on suit l'ordinateur. */
    }
  }, [mode]);

  useEffect(() => {
    const preference = window.matchMedia("(prefers-color-scheme: dark)");
    const appliquer = () => {
      const sombre = theme === "sombre" || (theme === "systeme" && preference.matches);
      document.documentElement.dataset.mode = sombre ? "dark" : "light";
    };
    appliquer();
    preference.addEventListener("change", appliquer);
    return () => preference.removeEventListener("change", appliquer);
  }, [theme]);
}

/* ---------------------------------------------------------------------- Coquille */

export function Coquille({ children }: { children: ReactNode }) {
  const { chemin, parametres } = useRoute();

  useEffect(() => {
    document.getElementById("contenu")?.scrollTo({ top: 0 });
  }, [chemin]);

  return (
    <Sidebar.Provider defaultOpen={parametres.get("menu") !== "reduit"} collapsible="icon" className="h-dvh min-h-0!">
      <a href="#contenu" onClick={(e) => { e.preventDefault(); document.getElementById("contenu")?.focus(); }} className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:rounded-lg focus:bg-kumo-base focus:px-3 focus:py-2 focus:text-sm focus:ring-2 focus:ring-kumo-brand">
        Aller au contenu
      </a>
      <MenuLateral />
      <div className="flex min-w-0 flex-1 flex-col">
        <BarreHaut />
        <main id="contenu" tabIndex={-1} className="relative flex min-h-0 flex-1 flex-col overflow-x-clip overflow-y-auto outline-none">
          {children}
          <PiedDePage />
        </main>
      </div>
    </Sidebar.Provider>
  );
}

export { Touche };
