import { source } from "@donnees";
import { Banner, Button, Collapsible, DropdownMenu, Empty, Input, InputGroup, LayerCard, LayerDialog, LinkButton, Loader, Pagination, Select, Table, Toolbar, Tooltip, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, ArrowsDownUpIcon, CaretRightIcon, DesktopTowerIcon, DotsThreeIcon, DownloadSimpleIcon, EyeIcon, FunnelSimpleIcon, ListMagnifyingGlassIcon,
  MagnifyingGlassIcon, PlusIcon, PowerIcon, TrashIcon, XIcon,
} from "@phosphor-icons/react";
import { useCallback, useRef, useState, type ReactNode } from "react";
import { AideDemarrage, TouchesMarques } from "../aide.tsx";
import { ErreurApi, ErreurCoupure, SessionTerminee } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { AppareilListe, DerniereOperation, EtatAppareil, ListeAppareils, Moi, Presence, RequeteListe, SystemeAppareil } from "../api/types.ts";
import { BadgeEtat, BoutonDoc, Cadre, CaseEntete, CaseLigne, ETATS, EnTete, LogoFamille, Page, iconeAppareil, nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { annoncer } from "../messages.ts";
import { aller, lien, remplacer, useRoute } from "../route.ts";
import { famille } from "../systemes.ts";
import { depuis, quandExact } from "../temps.ts";
import { InstallationGroupee } from "./groupee.tsx";
import { FenetreAction, actionsRefusees, type DemandeAction, type NomAction } from "./actions.tsx";

/* ------------------------------------------------------------- Lire un appareil */

export const estInstallable = (a: AppareilListe) => a.display_state === "pret" || a.display_state === "installe";
export const operationEnCours = (a: AppareilListe) => a.display_state === "effacement" || a.display_state === "diagnostic";

/** L’écran qui suit ce qui est en cours ou a échoué sur l’appareil. */
export function suiviDe(a: AppareilListe): { vers: "suivi" | "operation"; titre: string } | undefined {
  const nature = a.last_operation?.kind;
  if (a.display_state === "effacement") return { vers: "operation", titre: "Suivre l’effacement" };
  if (a.display_state === "diagnostic") return { vers: "operation", titre: "Suivre le test" };
  if (a.display_state === "echec") {
    // Après un échec, le moteur peut aussi avoir annulé autre chose : on ne nomme que ce qui a échoué.
    const rate = a.last_operation?.outcome === "failed" ? nature : undefined;
    if (rate === "wipe" || rate === "disktest") return { vers: "operation", titre: rate === "wipe" ? "Voir l’effacement" : "Voir le test" };
    return rate === "install" ? { vers: "suivi", titre: "Suivre l’installation" } : undefined;
  }
  if (a.display_state === "programmee" || a.display_state === "installation") return { vers: "suivi", titre: "Suivre l’installation" };
  return undefined;
}

export const nomSysteme = ({ family, version }: SystemeAppareil): string => (version ? `${famille(family).nom} ${version}` : famille(family).nom);

/** Ce que l’appareil fait sur le réseau, quand on le sait : il n’existe pas de signal « en ligne ». */
export function presenceDe(presence: Presence | null): string | undefined {
  if (!presence) return undefined;
  if (presence.kind === "rescue") return "Mode récupération";
  if (presence.kind === "offline") return "Probablement éteint";
  const minutes = Math.max(1, Math.ceil((Date.parse(presence.until) - Date.now()) / 60_000));
  return `Allumé, attend une instruction, s’éteint dans ${minutes}\u00a0min`;
}

export const OPERATIONS: Record<DerniereOperation["kind"], { nom: string; feminin?: boolean }> = {
  install: { nom: "Installation", feminin: true },
  wipe: { nom: "Effacement" },
  disktest: { nom: "Test de disque" },
  inventory: { nom: "Inventaire" },
  other: { nom: "Opération", feminin: true },
};

const RESULTATS: Record<DerniereOperation["outcome"], [string, string]> = {
  pending: ["en attente", "en attente"],
  running: ["en cours", "en cours"],
  success: ["réussi", "réussie"],
  failed: ["en échec", "en échec"],
  cancelled: ["annulé", "annulée"],
  closed: ["clos sans résultat", "close sans résultat"],
};

/** Ce qu’on peut faire d’un appareil depuis la liste, selon les droits du compte. */
export function entreesLigne(a: AppareilListe, moi: Moi | undefined) {
  const vers = `/appareils/${a.id}`;
  const suivi = peut(moi, "activity.read") ? suiviDe(a) : undefined;
  return [
    { titre: "Voir la fiche", vers, icone: EyeIcon },
    ...(suivi ? [{ titre: suivi.titre, vers: `${vers}/${suivi.vers}`, icone: ListMagnifyingGlassIcon }] : []),
    ...(estInstallable(a) && peut(moi, "deployments.write") ? [{ titre: "Installer un système", vers: `${vers}/installer`, icone: DownloadSimpleIcon }] : []),
  ];
}

/* -------------------------------------------------------------------- Les filtres */

type Regroupement = "tous" | "traiter" | "prets" | "cours" | "installes" | "echecs";
/** Un regroupement, ou un état précis (`e:pret`). */
type Filtre = Regroupement | `e:${EtatAppareil}`;
const REGROUPEMENTS: Record<Regroupement, { libelle: string; groupe?: NonNullable<RequeteListe["group"]> }> = {
  tous: { libelle: "Tous les états" },
  traiter: { libelle: "À traiter", groupe: "attention" },
  prets: { libelle: "Prêts à installer", groupe: "ready" },
  cours: { libelle: "En cours", groupe: "running" },
  installes: { libelle: "Installés", groupe: "installed" },
  echecs: { libelle: "En échec", groupe: "failed" },
};
const ETATS_PRECIS = Object.keys(ETATS) as EtatAppareil[];
const estFiltre = (v: string): v is Filtre => Object.hasOwn(REGROUPEMENTS, v) || (v.startsWith("e:") && Object.hasOwn(ETATS, v.slice(2)));

type Tri = "etat" | "nom" | "recent" | "vu";
const TRIS: Record<Tri, { libelle: string; sort: RequeteListe["sort"] }> = {
  etat: { libelle: "À traiter d’abord", sort: "state" },
  nom: { libelle: "Nom", sort: "name" },
  recent: { libelle: "Ajoutés récemment", sort: "recent" },
  vu: { libelle: "Dernière apparition", sort: "seen" },
};

/** Ce que la personne a choisi à l’écran. */
export interface Vue {
  texte: string;
  filtre: Filtre;
  tri: Tri;
  page: number;
  parPage: number;
}

export function requeteDe({ texte, filtre, tri, page, parPage }: Vue): RequeteListe {
  const q = texte.trim();
  const etat = filtre.startsWith("e:") ? (filtre.slice(2) as EtatAppareil) : undefined;
  const groupe = etat ? undefined : REGROUPEMENTS[filtre as Regroupement].groupe;
  return { ...(q ? { q } : {}), ...(groupe ? { group: groupe } : {}), ...(etat ? { state: etat } : {}), sort: TRIS[tri].sort, page, per_page: parPage };
}

/* ------------------------------------------------------------------------- Écran */

export function Appareils() {
  const moi = useMoi();
  const { parametres } = useRoute();
  const etatDemande = parametres.get("etat");
  const [vue, setVue] = useState<Vue>(() => ({ texte: "", filtre: etatDemande && estFiltre(etatDemande) ? etatDemande : "tous", tri: "etat", page: 1, parPage: 25 }));
  // La recherche part au serveur un court instant après la dernière frappe.
  const [cherche, setCherche] = useState("");
  const minuteur = useRef<number>(undefined);
  const [aide, setAide] = useState(false);
  const [choisis, setChoisis] = useState<string[]>([]);
  const [demande, setDemande] = useState<DemandeAction | null>(null);
  const [groupee, setGroupee] = useState<AppareilListe[] | null>(null);
  const { filtre, tri, page, parPage } = vue;
  const lire = useCallback(() => source.liste(requeteDe({ texte: cherche, filtre, tri, page, parPage })), [cherche, filtre, tri, page, parPage]);
  // Pendant une sélection, la liste ne bouge pas sous la souris.
  const { donnees, erreur } = useLecture(lire, choisis.length ? undefined : 5000);

  // La fenêtre garde les appareils choisis, que la liste les montre encore ou non.
  const installerGroupe = (appareils: AppareilListe[]) => setGroupee(appareils);
  const agir = (nom: NomAction, appareils: AppareilListe[]) => {
    const [appareil] = appareils;
    if (!appareil) return;
    if (nom === "supprimer") setDemande({ nom, appareils, apres: () => setChoisis([]) });
    else if (nom !== "tester" && nom !== "effacer" && nom !== "modele") setDemande({ nom, appareil });
  };

  const changer = (choix: Partial<Vue>) => {
    // La sélection ne porte que sur les lignes affichées.
    setChoisis([]);
    // Un autre filtre, un autre tri ou une autre recherche repartent de la première page.
    setVue((avant) => ({ ...avant, page: 1, ...choix }));
    const { texte } = choix;
    if (texte === undefined) return;
    window.clearTimeout(minuteur.current);
    if (texte) minuteur.current = window.setTimeout(() => setCherche(texte), 250);
    else setCherche("");
  };
  const actualiser = () =>
    void lire().then(
      () => {
        invalider();
        annoncer("Liste à jour", undefined, "default");
      },
      (refus: Error) => annoncer("La liste n’a pas pu être actualisée", refus.message, "error"),
    );

  return (
    <>
      <VueAppareils moi={moi} donnees={donnees} erreur={erreur} vue={vue} changer={changer} aide={() => setAide(true)} actualiser={actualiser} choisis={choisis} choisir={setChoisis} agir={agir} installerGroupe={installerGroupe} />
      <FenetreAction demande={demande} fermer={() => setDemande(null)} />
      {groupee && <InstallationGroupee appareils={groupee} fermer={() => { setGroupee(null); setChoisis([]); }} />}
      <AideDemarrage ouvert={aide} fermer={() => setAide(false)} />
      <FenetreAjout ouvert={parametres.get("ajouter") === "1" && peut(moi, "devices.write")} fermer={() => remplacer("/appareils")} />
    </>
  );
}

interface Selection {
  choisis?: string[];
  choisir?: (ids: string[]) => void;
  agir?: (nom: NomAction, appareils: AppareilListe[]) => void;
  installerGroupe?: (appareils: AppareilListe[]) => void;
}

export function VueAppareils({ moi, donnees, erreur, vue, changer, aide, actualiser, choisis = [], choisir = () => {}, agir = () => {}, installerGroupe = () => {} }: Selection & {
  moi: Moi | undefined;
  donnees: ListeAppareils | undefined;
  erreur: Error | undefined;
  vue: Vue;
  changer: (choix: Partial<Vue>) => void;
  aide: () => void;
  actualiser: () => void;
}) {
  const ajouter = peut(moi, "devices.write");
  return (
    <Page>
      <EnTete
        titre="Appareils"
        etiquette={<BoutonDoc surClic={aide}>Comment ça marche ?</BoutonDoc>}
        texte="Les ordinateurs que TWT Deploy a vus sur le réseau. Démarrez-en un par le réseau : il s’ajoute ici tout seul."
        actions={ajouter && (
          <Button variant="primary" icon={PlusIcon} onClick={() => aller("/appareils?ajouter=1")}>
            Ajouter un appareil
          </Button>
        )}
      />

      {erreur && donnees && <Banner className="mb-4" variant="alert" title="La liste n’a pas pu être actualisée" description={erreur.message} />}

      {!donnees ? (
        erreur ? (
          <p role="alert" className="m-0 rounded-xl px-6 py-14 text-center text-base text-kumo-default ring ring-kumo-hairline">{erreur.message}</p>
        ) : (
          <div className="flex justify-center py-14"><Loader aria-label="Chargement de la liste" /></div>
        )
      ) : donnees.counts.all === 0 ? (
        <AucunAppareil surAide={aide} ajouter={ajouter} />
      ) : (
        <Liste moi={moi} donnees={donnees} vue={vue} changer={changer} actualiser={actualiser} choisis={choisis} choisir={choisir} agir={agir} installerGroupe={installerGroupe} />
      )}
    </Page>
  );
}

function Liste({ moi, donnees, vue, changer, actualiser, choisis, choisir, agir, installerGroupe }: Required<Selection> & { moi: Moi | undefined; donnees: ListeAppareils; vue: Vue; changer: (choix: Partial<Vue>) => void; actualiser: () => void }) {
  const { devices, counts, total, page, per_page } = donnees;
  const supprime = peut(moi, "devices.delete");
  const installe = peut(moi, "deployments.write");
  const selectionnable = supprime || installe;
  const selection = devices.filter((a) => choisis.includes(a.id));
  const basculer = (id: string) => choisir(choisis.includes(id) ? choisis.filter((x) => x !== id) : [...choisis, id]);
  const debut = (page - 1) * per_page + 1;
  const filtrer = (f: Filtre) => changer({ filtre: vue.filtre === f ? "tous" : f });
  const s = (n: number) => (n > 1 ? "s" : "");
  return (
    <>
      <div className="relative mb-4">
        <div aria-hidden="true" className="absolute top-1/2 left-[-100vw] h-px w-[300vw] bg-kumo-hairline" />
        <div className="double-bordure relative">
          <Toolbar className="w-full">
            <Toolbar.InputGroup aria-label="Rechercher un appareil" className="min-w-0 flex-1">
              <InputGroup.Addon>
                <MagnifyingGlassIcon />
              </InputGroup.Addon>
              <InputGroup.Input placeholder="#42, nom, adresse IP ou MAC" value={vue.texte} onChange={(e) => changer({ texte: e.target.value })} />
            </Toolbar.InputGroup>
            <Select
              aria-label="Filtrer par état"
              value={vue.filtre}
              onValueChange={(v) => changer({ filtre: v as Filtre })}
              items={Object.fromEntries([...Object.entries(REGROUPEMENTS).map(([k, f]) => [k, f.libelle]), ...ETATS_PRECIS.map((e) => [`e:${e}`, ETATS[e].libelle])])}
              render={<Toolbar.Button icon={FunnelSimpleIcon} className="max-sm:[&>span]:hidden" />}
            >
              <Select.Option value="tous">Tous les états</Select.Option>
              <Select.Separator />
              <Select.Group>
                <Select.GroupLabel>Regroupements</Select.GroupLabel>
                {(Object.keys(REGROUPEMENTS) as Regroupement[]).filter((k) => k !== "tous").map((k) => (
                  <Select.Option key={k} value={k}>{REGROUPEMENTS[k].libelle}</Select.Option>
                ))}
              </Select.Group>
              <Select.Separator />
              <Select.Group>
                <Select.GroupLabel>Un état précis</Select.GroupLabel>
                {ETATS_PRECIS.filter((e) => e !== "echec").map((e) => (
                  <Select.Option key={e} value={`e:${e}`}>{ETATS[e].libelle}</Select.Option>
                ))}
              </Select.Group>
            </Select>
            <Select
              aria-label="Trier"
              value={vue.tri}
              onValueChange={(v) => changer({ tri: v as Tri })}
              items={Object.fromEntries(Object.entries(TRIS).map(([k, t]) => [k, t.libelle]))}
              render={<Toolbar.Button icon={ArrowsDownUpIcon} className="max-md:hidden" />}
            />
            <Toolbar.Button icon={ArrowClockwiseIcon} aria-label="Actualiser la liste" onClick={actualiser} />
          </Toolbar>
        </div>
      </div>

      <LayerCard>
        <LayerCard.Secondary className="flex min-h-[56px] flex-wrap items-center justify-between gap-x-4 gap-y-2 py-3 font-normal max-sm:pt-4 max-sm:pb-5">
          {selection.length > 0 ? (
            <>
              <span className="flex items-center gap-2 text-sm text-kumo-default">
                <Button variant="ghost" size="xs" shape="square" icon={XIcon} aria-label="Annuler la sélection" onClick={() => choisir([])} />
                {selection.length} appareil{s(selection.length)} sélectionné{s(selection.length)}
              </span>
              <span className="flex gap-2">
                {installe && selection.length > 1 && <Button size="sm" variant="secondary" onClick={() => installerGroupe(selection)}>Installer…</Button>}
                {supprime && <Button size="sm" variant="secondary-destructive" onClick={() => agir("supprimer", selection)}>Supprimer…</Button>}
              </span>
            </>
          ) : (
            <span className="chiffres flex flex-wrap gap-x-1.5 text-sm text-kumo-subtle">
              <span>{counts.all} appareil{s(counts.all)} :</span>
              <Compteur actif={vue.filtre === "prets"} surClic={() => filtrer("prets")}>{counts.ready} prêt{s(counts.ready)} à installer</Compteur>·
              <Compteur actif={vue.filtre === "traiter"} surClic={() => filtrer("traiter")}>{counts.attention} à traiter</Compteur>·
              <Compteur actif={vue.filtre === "cours"} surClic={() => filtrer("cours")}>{counts.running} en cours</Compteur>·
              <Compteur actif={vue.filtre === "installes"} surClic={() => filtrer("installes")}>{counts.installed} installé{s(counts.installed)}</Compteur>
            </span>
          )}
        </LayerCard.Secondary>
        <LayerCard.Primary className="@container overflow-hidden p-0">
          {devices.length === 0 ? (
            <div className="flex flex-col items-center gap-3 px-6 py-14 text-center">
              <p className="m-0 text-base text-kumo-subtle">Aucun appareil ne correspond à cette recherche.</p>
              <Button size="sm" onClick={() => changer({ texte: "", filtre: "tous" })}>Tout afficher</Button>
            </div>
          ) : (
            <>
              <div className="@max-[820px]:hidden">
                <Table className="tableau">
                  <Table.Header variant="compact">
                    <Table.Row>
                      {selectionnable && (
                        <CaseEntete
                          checked={devices.every((a) => choisis.includes(a.id))}
                          indeterminate={selection.length > 0 && selection.length < devices.length}
                          onCheckedChange={(v) => choisir(v ? devices.map((a) => a.id) : [])}
                        />
                      )}
                      <Table.Head>Appareil</Table.Head>
                      <Table.Head>État</Table.Head>
                      <Table.Head>Système</Table.Head>
                      <Table.Head>Adresse IP</Table.Head>
                      <Table.Head className="@max-[1040px]:hidden">Dernier démarrage réseau</Table.Head>
                      <Table.Head><span className="sr-only">Actions</span></Table.Head>
                    </Table.Row>
                  </Table.Header>
                  <Table.Body>
                    {devices.map((a) => <LigneTableau key={a.id} appareil={a} moi={moi} agir={agir} choisi={selectionnable ? choisis.includes(a.id) : undefined} basculer={() => basculer(a.id)} />)}
                  </Table.Body>
                </Table>
              </div>
              <ul className="m-0 list-none p-0 @min-[820px]:hidden">
                {devices.map((a) => <LigneMobile key={a.id} appareil={a} moi={moi} agir={agir} />)}
              </ul>
            </>
          )}
        </LayerCard.Primary>
        {devices.length > 0 && (
          <LayerCard.Secondary className="chiffres min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">
            {total === 1 ? "1 appareil affiché" : `${debut} à ${debut + devices.length - 1} sur ${total}`}
            <Tooltip content="La liste se met à jour toute seule." render={<span className="ml-3 cursor-help underline decoration-dotted underline-offset-2" tabIndex={0} />}>
              Actualisée toutes les 5 s
            </Tooltip>
          </LayerCard.Secondary>
        )}
      </LayerCard>
      {total > 25 && (
        <div className="mt-4">
          <Pagination
            page={page}
            setPage={(n) => changer({ page: n })}
            perPage={per_page}
            totalCount={total}
            labels={{ navigation: "Pages", firstPage: "Première page", previousPage: "Page précédente", nextPage: "Page suivante", lastPage: "Dernière page", pageNumber: "Numéro de page", pageSize: "Appareils par page" }}
          >
            <Pagination.Info>{({ pageShowingRange, totalCount }) => <span className="chiffres">{pageShowingRange} sur {totalCount}</span>}</Pagination.Info>
            <Pagination.Separator />
            <Pagination.PageSize value={per_page} onChange={(n) => changer({ parPage: n })} options={[25, 50, 100]} label="Par page :" />
          </Pagination>
        </div>
      )}
    </>
  );
}

function Compteur({ actif, surClic, children }: { actif: boolean; surClic: () => void; children: ReactNode }) {
  return (
    <button type="button" aria-pressed={actif} onClick={surClic} className={cn("cursor-pointer rounded text-sm hover:text-kumo-default hover:underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none", actif ? "font-medium text-kumo-default underline" : "text-kumo-subtle")}>
      {children}
    </button>
  );
}

function SystemeInstalle({ a }: { a: AppareilListe }) {
  if (!a.system) return <span className="text-kumo-subtle" aria-label="Aucun">–</span>;
  return (
    <span className="flex items-center gap-2 whitespace-nowrap">
      <LogoFamille id={a.system.family} taille={16} />
      {/* « 11 25H2 » est trop long pour une colonne : la fiche le dit en entier. */}
      {a.system.family === "windows" ? nomSysteme({ ...a.system, version: a.system.version?.replace(/ \d\dH\d$/, "") ?? null }) : nomSysteme(a.system)}
    </span>
  );
}

/** La dernière opération menée sur l’appareil, avec le chemin vers son détail. */
function LigneOperation({ appareil: a, moi, className }: { appareil: AppareilListe; moi: Moi | undefined; className?: string }) {
  const derniere = a.last_operation;
  if (!derniere || !peut(moi, "activity.read")) return null;
  const { nom, feminin } = OPERATIONS[derniere.kind];
  const suivi = derniere.kind === "install" || operationEnCours(a) ? suiviDe(a)?.vers : undefined;
  return (
    <a href={lien(`/appareils/${a.id}/${suivi ?? "activite"}`)} className={cn("block text-sm whitespace-nowrap text-kumo-subtle no-underline hover:underline", className)}>
      {nom} {RESULTATS[derniere.outcome][feminin ? 1 : 0]}, {depuis(derniere.at)}
    </a>
  );
}

function MenuLigne({ a, moi, agir }: { a: AppareilListe; moi: Moi | undefined; agir: Required<Selection>["agir"] }) {
  const refus = actionsRefusees(a);
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${nomAppareil(a)}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
      <DropdownMenu.Content className="min-w-60">
        {entreesLigne(a, moi).map((e) => <DropdownMenu.LinkItem key={e.vers} href={lien(e.vers)} icon={e.icone}>{e.titre}</DropdownMenu.LinkItem>)}
        {peut(moi, "devices.power") && !refus.alimentation && (
          <>
            <DropdownMenu.Separator />
            {!refus.autres && <DropdownMenu.Item icon={ArrowClockwiseIcon} onClick={() => agir("inventaire", [a])}>Refaire l’inventaire…</DropdownMenu.Item>}
            <DropdownMenu.Item icon={PowerIcon} onClick={() => agir("redemarrer", [a])}>Redémarrer…</DropdownMenu.Item>
          </>
        )}
        {peut(moi, "devices.delete") && (
          <>
            <DropdownMenu.Separator />
            <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => agir("supprimer", [a])}>Supprimer…</DropdownMenu.Item>
          </>
        )}
      </DropdownMenu.Content>
    </DropdownMenu>
  );
}

/** Le bouton mis en avant sur la ligne, quand l’état de l’appareil en appelle un. */
function BoutonLigne({ a, moi, nomme }: { a: AppareilListe; moi: Moi | undefined; nomme?: boolean }) {
  const vers = `/appareils/${a.id}`;
  const libelle = (verbe: string) => (nomme ? { "aria-label": `${verbe} ${nomAppareil(a)}` } : {});
  if (a.display_state === "inconnu") return <LinkButton href={lien(vers)} size="sm" variant="secondary" {...libelle("Vérifier")}>Vérifier</LinkButton>;
  if (a.display_state === "pret" && peut(moi, "deployments.write")) return <LinkButton href={lien(`${vers}/installer`)} size="sm" variant="secondary" {...libelle("Installer")}>Installer</LinkButton>;
  const suivi = peut(moi, "activity.read") ? suiviDe(a) : undefined;
  return suivi ? <LinkButton href={lien(`${vers}/${suivi.vers}`)} size="sm" variant="secondary" {...libelle("Suivre")}>Suivre</LinkButton> : null;
}

function LigneTableau({ appareil: a, moi, agir, choisi, basculer }: { appareil: AppareilListe; moi: Moi | undefined; agir: Required<Selection>["agir"]; choisi: boolean | undefined; basculer: () => void }) {
  const Icone = iconeAppareil(a);
  const vers = `/appareils/${a.id}`;
  const presence = presenceDe(a.presence);
  return (
    <Table.Row
      variant={choisi ? "selected" : "default"}
      className="cursor-pointer"
      onClick={(e) => {
        if (!(e.target as HTMLElement).closest("a,button,input,label,[role=checkbox],[role=menu]")) aller(vers);
      }}
    >
      {choisi !== undefined && <CaseLigne libelle={`Sélectionner ${nomAppareil(a)}`} checked={choisi} onCheckedChange={basculer} />}
      <Table.Cell>
        <span className="flex items-center gap-3">
          <Cadre><Icone size={18} /></Cadre>
          <span className="min-w-0">
            <span className="flex items-baseline gap-2 whitespace-nowrap">
              <a href={lien(vers)} className="font-medium text-kumo-default no-underline hover:underline">{nomAppareil(a)}</a>
              <span className="chiffres text-sm text-kumo-subtle">#{a.number}</span>
            </span>
            <span className="block text-sm whitespace-nowrap text-kumo-subtle">{a.hostname ? (a.model ? `${a.vendor} ${a.model}` : <span className="donnee">{a.mac}</span>) : "Sans nom"}</span>
          </span>
        </span>
      </Table.Cell>
      <Table.Cell>
        <Tooltip content={<span className="block max-w-60 text-pretty">{ETATS[a.display_state].explication}</span>} render={<span className="inline-flex" />}>
          <BadgeEtat etat={a.display_state} />
        </Tooltip>
        <LigneOperation appareil={a} moi={moi} className="mt-1" />
      </Table.Cell>
      <Table.Cell><SystemeInstalle a={a} /></Table.Cell>
      <Table.Cell>{a.ip ? <span className="donnee">{a.ip}</span> : <span className="text-kumo-subtle">–</span>}</Table.Cell>
      <Table.Cell className="@max-[1040px]:hidden">
        <span className="block whitespace-nowrap text-kumo-subtle" title={a.last_boot_at ? quandExact(a.last_boot_at) : "Cet appareil n’a pas encore démarré par le réseau"}>{a.last_boot_at ? depuis(a.last_boot_at) : "jamais"}</span>
        {presence && <span className="mt-1 block max-w-60 text-sm text-pretty text-kumo-default">{presence}</span>}
      </Table.Cell>
      <Table.Cell>
        <span className="flex items-center justify-end gap-1">
          <BoutonLigne a={a} moi={moi} nomme />
          <MenuLigne a={a} moi={moi} agir={agir} />
        </span>
      </Table.Cell>
    </Table.Row>
  );
}

function LigneMobile({ appareil: a, moi, agir }: { appareil: AppareilListe; moi: Moi | undefined; agir: Required<Selection>["agir"] }) {
  const Icone = iconeAppareil(a);
  const presence = presenceDe(a.presence);
  return (
    <li className="relative flex items-start gap-3 border-t border-kumo-hairline py-3.5 pr-2 pl-4 first:border-t-0">
      <Cadre><Icone size={18} /></Cadre>
      <div className="min-w-0 flex-1">
        <a href={lien(`/appareils/${a.id}`)} className="block font-medium text-kumo-default no-underline after:absolute after:inset-0">{nomAppareil(a)}</a>
        <div className="mt-0.5 flex flex-wrap gap-x-2 text-sm text-kumo-subtle">
          <span className="chiffres">#{a.number}</span>
          {a.hostname && a.model && <span>{a.vendor} {a.model}</span>}
          <span className="donnee">{a.ip ?? a.mac}</span>
        </div>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <BadgeEtat etat={a.display_state} />
          {a.system && <span className="text-sm"><SystemeInstalle a={a} /></span>}
        </div>
        <LigneOperation appareil={a} moi={moi} className="relative z-1 mt-1.5 w-fit" />
        {presence && <div className="mt-1 text-sm text-kumo-subtle">{presence}</div>}
      </div>
      <div className="relative z-1 flex items-center gap-1">
        <BoutonLigne a={a} moi={moi} />
        <MenuLigne a={a} moi={moi} agir={agir} />
      </div>
    </li>
  );
}

function AucunAppareil({ surAide, ajouter }: { surAide: () => void; ajouter: boolean }) {
  return (
    <LayerCard>
      <LayerCard.Primary className="px-6 py-14">
        <Empty
          icon={<DesktopTowerIcon size={40} className="text-kumo-subtle" />}
          title="Aucun appareil pour le moment"
          description="Démarrez un ordinateur par le réseau : TWT Deploy le reconnaît, lit son matériel et l’ajoute ici."
          contents={
            <div className="flex flex-wrap justify-center gap-2">
              <Button variant="primary" onClick={surAide}>Voir comment faire</Button>
              {ajouter && <LinkButton href={lien("/appareils?ajouter=1")} variant="secondary">Déclarer un appareil</LinkButton>}
            </div>
          }
          className="border-0 bg-transparent"
        />
      </LayerCard.Primary>
    </LayerCard>
  );
}

/* ------------------------------------------------------------------------- Ajout */

const MAC_VALIDE = /^([0-9a-f]{2}:){5}[0-9a-f]{2}$/;
/** La règle du moteur (`valid_hostname`). */
const NOM_VALIDE = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;

interface Saisie {
  mac: string;
  nom: string;
  manuel: boolean;
  essaye: boolean;
  envoi: boolean;
  /** Ce que le serveur a refusé, sous le champ qu’il désigne. */
  refus?: { champ?: string | undefined; message: string };
}

const VIDE: Saisie = { mac: "", nom: "", manuel: false, essaye: false, envoi: false };

function FenetreAjout({ ouvert, fermer }: { ouvert: boolean; fermer: () => void }) {
  const [saisie, setSaisie] = useState(VIDE);
  // Rouverte, la fenêtre repart vide ; ajusté pendant le rendu, sans effet.
  const [etaitOuvert, setEtaitOuvert] = useState(ouvert);
  if (ouvert !== etaitOuvert) {
    setEtaitOuvert(ouvert);
    if (ouvert) setSaisie(VIDE);
  }
  const { mac, nom, manuel, essaye, envoi, refus } = saisie;
  const changer = (choix: Partial<Saisie>) => setSaisie((avant) => ({ ...avant, ...choix }));

  const propre = mac.trim().toLowerCase().replaceAll("-", ":");
  const formatMac = MAC_VALIDE.test(propre) ? undefined : "Six groupes de deux caractères, de 0 à 9 et de a à f. Exemple : 02:00:00:00:00:0c";
  const formatNom = nom && !NOM_VALIDE.test(nom) ? "Lettres minuscules sans accent, chiffres et tirets seulement. Exemple : atelier-10" : undefined;
  const erreurMac = (essaye ? formatMac : undefined) ?? (refus?.champ === "mac" ? refus.message : undefined);
  const erreurNom = formatNom ?? (refus?.champ === "hostname" ? refus.message : undefined);

  const ajouter = () => {
    changer({ essaye: true });
    if (formatMac || formatNom) return;
    setSaisie(({ refus: _, ...avant }) => ({ ...avant, envoi: true }));
    source.ajouterAppareil({ mac: propre, ...(nom ? { hostname: nom } : {}) }).then(
      () => {
        fermer();
        annoncer("Appareil déclaré", "Il sera complété dès son premier démarrage par le réseau.");
        invalider();
      },
      (erreur: Error) => {
        if (erreur instanceof SessionTerminee) return;
        const message = erreur instanceof ErreurCoupure ? "Le serveur ne répond pas. Vérifiez la liste avant de recommencer." : erreur.message;
        changer({ envoi: false, refus: { champ: erreur instanceof ErreurApi ? erreur.champ : undefined, message } });
      },
    );
  };

  return (
    // Fermer pendant l’envoi laisserait croire que rien n’est parti.
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && !envoi && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Ajouter un appareil</LayerDialog.Title>
        <LayerDialog.Description>Rien à saisir ici : démarrez l’appareil par le réseau, il s’ajoute tout seul.</LayerDialog.Description>
        <LayerDialog.Body>
          <p className="m-0 text-base text-pretty text-kumo-default">
            Branchez-le par câble, puis allumez-le en appuyant plusieurs fois sur la touche de sa marque. Choisissez ensuite « Network Boot », « PXE » ou « LAN ».
          </p>
          <div className="mt-3 rounded-lg p-4 ring ring-kumo-hairline"><TouchesMarques /></div>
          <Collapsible.Root open={manuel} onOpenChange={(o) => changer({ manuel: o })} className="mt-4">
            <Collapsible.Trigger
              render={
                <Button variant="ghost" size="sm" className="-ml-2.5">
                  <CaretRightIcon size={14} className={cn("transition-transform duration-200", manuel && "rotate-90")} />
                  Le déclarer à l’avance avec son adresse MAC
                </Button>
              }
            />
            <Collapsible.Panel>
              <div className="flex flex-col gap-4 pt-3 pb-1">
                <Input
                  label="Adresse MAC" placeholder="02:00:00:00:00:0c" value={mac} onChange={(e) => setSaisie(({ refus: _, ...avant }) => ({ ...avant, mac: e.target.value }))}
                  className="font-mono" spellCheck={false} autoCapitalize="none" description="Souvent imprimée sur une étiquette de l’appareil."
                  {...(erreurMac ? { error: erreurMac, "aria-invalid": true } : {})}
                />
                <Input
                  label="Nom" required={false} placeholder="atelier-10" value={nom} onChange={(e) => setSaisie(({ refus: _, ...avant }) => ({ ...avant, nom: e.target.value }))}
                  spellCheck={false} autoCapitalize="none" {...(erreurNom ? { error: erreurNom, "aria-invalid": true } : {})}
                />
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
          {refus && refus.champ !== "mac" && refus.champ !== "hostname" && <p role="alert" className="mt-3 mb-0 text-base text-kumo-danger">{refus.message}</p>}
        </LayerDialog.Body>
        {manuel && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action onClick={ajouter} disabled={envoi}>Déclarer l’appareil</LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
