import { Button, Collapsible, DropdownMenu, Empty, Input, InputGroup, LayerCard, LayerDialog, LinkButton, Pagination, Select, Table, Toolbar, Tooltip, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, ArrowsDownUpIcon, CaretRightIcon, DesktopTowerIcon, DotsThreeIcon, DownloadSimpleIcon, EyeIcon, FunnelSimpleIcon, ListMagnifyingGlassIcon,
  MagnifyingGlassIcon, PlusIcon, PowerIcon, TrashIcon, XIcon,
} from "@phosphor-icons/react";
import { useEffect, useMemo, useState } from "react";
import { AideDemarrage, TouchesMarques } from "../aide.tsx";
import { BadgeEtat, BoutonDoc, Cadre, ETATS, EnTete, LogoFamille, Page, iconeAppareil } from "../composants.tsx";
import { famille, type Appareil, type Etat, type Issue } from "../donnees.ts";
import { FenetreAction, actionsRefusees, type NomAction } from "./actions.tsx";
import { InstallationGroupee } from "./groupee.tsx";
import { annoncer, declarerAppareil, nomAppareil, presence, trouverImage, useMaquette } from "../magasin.ts";
import { aller, lien, remplacer, useRoute } from "../route.ts";

type Regroupement = "tous" | "traiter" | "prets" | "cours" | "installes" | "echecs";
/** Un regroupement, ou un état précis (`e:pret`). */
type Filtre = Regroupement | `e:${Etat}`;
const REGROUPEMENTS: Record<Regroupement, { libelle: string; etats: Etat[] | null }> = {
  tous: { libelle: "Tous les états", etats: null },
  traiter: { libelle: "À traiter", etats: ["echec", "inconnu", "aInventorier", "programmee"] },
  prets: { libelle: "Prêts à installer", etats: ["pret"] },
  cours: { libelle: "En cours", etats: ["installation", "inventaire", "effacement", "diagnostic"] },
  installes: { libelle: "Installés", etats: ["installe"] },
  echecs: { libelle: "En échec", etats: ["echec"] },
};
const ETATS_PRECIS = Object.keys(ETATS) as Etat[];
const etatsDe = (f: Filtre): Etat[] | null => (f.startsWith("e:") ? [f.slice(2) as Etat] : REGROUPEMENTS[f as Regroupement].etats);
const estFiltre = (v: string): v is Filtre => v in REGROUPEMENTS || (v.startsWith("e:") && v.slice(2) in ETATS);

type Tri = "etat" | "nom" | "recent";
const TRIS: Record<Tri, string> = { etat: "À traiter d’abord", nom: "Nom", recent: "Ajoutés récemment" };
const PRIORITE: Etat[] = ["echec", "inconnu", "aInventorier", "programmee", "installation", "inventaire", "effacement", "diagnostic", "pret", "attendu", "installe"];

/** Limite du moteur pour une installation ou une suppression groupée. */
const LOT_MAXIMUM = 100;

const simplifier = (t: string) => t.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");

export const estInstallable = (a: Appareil) => a.etat === "pret" || a.etat === "installe";
export const aUnSuivi = (a: Appareil) => ["programmee", "installation", "echec"].includes(a.etat);
export const operationEnCours = (a: Appareil) => a.etat === "effacement" || a.etat === "diagnostic";

export function Appareils() {
  const { appareils } = useMaquette();
  const { parametres } = useRoute();
  const [texte, setTexte] = useState("");
  const demandeEtat = parametres.get("etat");
  const [filtre, setFiltre] = useState<Filtre>(demandeEtat && estFiltre(demandeEtat) ? demandeEtat : "tous");
  const [tri, setTri] = useState<Tri>("etat");
  const [choisis, setChoisis] = useState<string[]>([]);
  const [aide, setAide] = useState(false);
  const [groupe, setGroupe] = useState(false);
  const [parPage, setParPage] = useState(25);
  const [page, setPage] = useState(1);
  const [action, setAction] = useState<{ nom: NomAction; appareils: Appareil[] } | null>(null);
  const ajout = parametres.get("ajouter") === "1";

  const visibles = useMemo(() => {
    const cherche = simplifier(texte.trim());
    const etats = etatsDe(filtre);
    return appareils
      .filter((a) => (!etats || etats.includes(a.etat)) && (!cherche || simplifier(`${nomAppareil(a)} ${a.marque} ${a.modele} ${a.mac} ${a.ip ?? ""} ${a.serie}`).includes(cherche)))
      .sort((a, b) => (tri === "etat" ? PRIORITE.indexOf(a.etat) - PRIORITE.indexOf(b.etat) : tri === "nom" ? nomAppareil(a).localeCompare(nomAppareil(b), "fr") : 0));
  }, [appareils, texte, filtre, tri]);

  useEffect(() => setChoisis((c) => c.filter((id) => appareils.some((a) => a.id === id))), [appareils]);

  const compte = (etats: Etat[]) => appareils.filter((a) => etats.includes(a.etat)).length;
  const selection = appareils.filter((a) => choisis.includes(a.id));
  const basculer = (id: string) => setChoisis((c) => (c.includes(id) ? c.filter((x) => x !== id) : [...c, id]));
  const filtrer = (f: Filtre) => setFiltre(filtre === f ? "tous" : f);

  return (
    <Page>
      <EnTete
        titre="Appareils"
        etiquette={<BoutonDoc surClic={() => setAide(true)}>Comment ça marche ?</BoutonDoc>}
        texte="Les ordinateurs que TWT Deploy a vus sur le réseau. Démarrez-en un par le réseau : il s’ajoute ici tout seul."
        actions={
          <Button variant="primary" icon={PlusIcon} onClick={() => aller("/appareils?ajouter=1")}>
            Ajouter un appareil
          </Button>
        }
      />

      {appareils.length === 0 ? (
        <AucunAppareil surAide={() => setAide(true)} />
      ) : (
        <>
          <div className="relative mb-4">
            <div aria-hidden="true" className="absolute top-1/2 left-[-100vw] h-px w-[300vw] bg-kumo-hairline" />
            <div className="double-bordure relative">
              <Toolbar className="w-full">
                <Toolbar.InputGroup aria-label="Rechercher un appareil" className="min-w-0 flex-1">
                  <InputGroup.Addon>
                    <MagnifyingGlassIcon />
                  </InputGroup.Addon>
                  <InputGroup.Input placeholder="Nom, adresse IP ou MAC" value={texte} onChange={(e) => setTexte(e.target.value)} />
                </Toolbar.InputGroup>
                <Select
                  aria-label="Filtrer par état"
                  value={filtre}
                  onValueChange={(v) => setFiltre(v as Filtre)}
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
                  value={tri}
                  onValueChange={(v) => setTri(v as Tri)}
                  items={TRIS}
                  render={<Toolbar.Button icon={ArrowsDownUpIcon} className="max-md:hidden" />}
                />
                <Toolbar.Button icon={ArrowClockwiseIcon} aria-label="Actualiser la liste" onClick={() => annoncer("Liste à jour", undefined, "default")} />
              </Toolbar>
            </div>
          </div>

          <LayerCard>
            <LayerCard.Secondary className="flex min-h-[56px] flex-wrap items-center justify-between gap-x-4 gap-y-2 py-3 font-normal max-sm:pt-4 max-sm:pb-5">
              {selection.length > 0 ? (
                <>
                  <span className="flex items-center gap-2 text-sm text-kumo-default">
                    <Button variant="ghost" size="xs" shape="square" icon={XIcon} aria-label="Annuler la sélection" onClick={() => setChoisis([])} />
                    {selection.length} {selection.length > 1 ? "appareils sélectionnés" : "appareil sélectionné"}
                  </span>
                  <span className="flex gap-2">
                    {selection.length > LOT_MAXIMUM && <span className="self-center text-sm text-kumo-default">{LOT_MAXIMUM} appareils au plus à la fois</span>}
                    <Button size="sm" variant="secondary" icon={DownloadSimpleIcon} disabled={selection.length > LOT_MAXIMUM} onClick={() => setGroupe(true)}>Installer un système…</Button>
                    <Button size="sm" variant="secondary-destructive" disabled={selection.length > LOT_MAXIMUM} onClick={() => setAction({ nom: "supprimer", appareils: selection })}>Supprimer…</Button>
                  </span>
                </>
              ) : (
                <span className="chiffres flex flex-wrap gap-x-1.5 text-sm text-kumo-subtle">
                  <span>{appareils.length} appareils :</span>
                  <Compteur actif={filtre === "prets"} surClic={() => filtrer("prets")}>{compte(["pret"])} prêts à installer</Compteur>·
                  <Compteur actif={filtre === "traiter"} surClic={() => filtrer("traiter")}>{compte(["echec", "inconnu", "aInventorier", "programmee"])} à traiter</Compteur>·
                  <Compteur actif={filtre === "cours"} surClic={() => filtrer("cours")}>{compte(["installation", "inventaire", "effacement", "diagnostic"])} en cours</Compteur>·
                  <Compteur actif={filtre === "installes"} surClic={() => filtrer("installes")}>{compte(["installe"])} installés</Compteur>
                </span>
              )}
            </LayerCard.Secondary>
            <LayerCard.Primary className="@container overflow-hidden p-0">
              {visibles.length === 0 ? (
                <div className="flex flex-col items-center gap-3 px-6 py-14 text-center">
                  <p className="m-0 text-base text-kumo-subtle">Aucun appareil ne correspond à cette recherche.</p>
                  <Button size="sm" onClick={() => { setTexte(""); setFiltre("tous"); }}>Tout afficher</Button>
                </div>
              ) : (
                <>
                  <div className="@max-[820px]:hidden">
                    <Table className="tableau">
                      <Table.Header variant="compact">
                        <Table.Row>
                          <Table.CheckHead
                            aria-label="Tout sélectionner"
                            checked={visibles.every((a) => choisis.includes(a.id))}
                            indeterminate={visibles.some((a) => choisis.includes(a.id)) && !visibles.every((a) => choisis.includes(a.id))}
                            onCheckedChange={(v) => setChoisis(v ? visibles.map((a) => a.id) : [])}
                          />
                          <Table.Head>Appareil</Table.Head>
                          <Table.Head>État</Table.Head>
                          <Table.Head>Système</Table.Head>
                          <Table.Head>Adresse IP</Table.Head>
                          <Table.Head className="@max-[1040px]:hidden">Dernier démarrage réseau</Table.Head>
                          <Table.Head><span className="sr-only">Actions</span></Table.Head>
                        </Table.Row>
                      </Table.Header>
                      <Table.Body>
                        {visibles.map((a) => (
                          <LigneTableau key={a.id} appareil={a} choisi={choisis.includes(a.id)} basculer={() => basculer(a.id)} surAction={(nom) => setAction({ nom, appareils: [a] })} />
                        ))}
                      </Table.Body>
                    </Table>
                  </div>
                  <ul className="m-0 list-none p-0 @min-[820px]:hidden">
                    {visibles.map((a) => (
                      <LigneMobile key={a.id} appareil={a} surAction={(nom) => setAction({ nom, appareils: [a] })} />
                    ))}
                  </ul>
                </>
              )}
            </LayerCard.Primary>
            {visibles.length > 0 && (
              <LayerCard.Secondary className="chiffres min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">
                {visibles.length === 1 ? "1 appareil affiché" : `1 à ${Math.min(visibles.length, parPage)} sur ${visibles.length}`}
                <Tooltip content="La liste se met à jour toute seule, sauf pendant une sélection." render={<span className="ml-3 cursor-help underline decoration-dotted underline-offset-2" tabIndex={0} />}>
                  Actualisée toutes les 5 s
                </Tooltip>
              </LayerCard.Secondary>
            )}
          </LayerCard>
          {visibles.length > parPage && (
            <div className="mt-4">
              <Pagination
                page={page}
                setPage={setPage}
                perPage={parPage}
                totalCount={visibles.length}
                labels={{ navigation: "Pages", firstPage: "Première page", previousPage: "Page précédente", nextPage: "Page suivante", lastPage: "Dernière page", pageNumber: "Numéro de page", pageSize: "Appareils par page" }}
              >
                <Pagination.Info>{({ pageShowingRange, totalCount }) => <span className="chiffres">{pageShowingRange} sur {totalCount}</span>}</Pagination.Info>
                <Pagination.Separator />
                <Pagination.PageSize value={parPage} onChange={setParPage} options={[25, 50, 100]} label="Par page :" />
              </Pagination>
            </div>
          )}
        </>
      )}

      <AideDemarrage ouvert={aide} fermer={() => setAide(false)} />
      <FenetreAjout ouvert={ajout} fermer={() => remplacer("/appareils")} />
      <InstallationGroupee ouvert={groupe} fermer={() => setGroupe(false)} appareils={selection} terminer={() => setChoisis([])} />
      <FenetreAction demande={action} fermer={() => setAction(null)} />
    </Page>
  );
}

function Compteur({ actif, surClic, children }: { actif: boolean; surClic: () => void; children: React.ReactNode }) {
  return (
    <button type="button" aria-pressed={actif} onClick={surClic} className={cn("cursor-pointer rounded text-sm hover:text-kumo-default hover:underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none", actif ? "font-medium text-kumo-default underline" : "text-kumo-subtle")}>
      {children}
    </button>
  );
}

function SystemeInstalle({ a }: { a: Appareil }) {
  const image = a.etat === "installe" ? trouverImage(a.image) : undefined;
  if (!image) return <span className="text-kumo-subtle" aria-label="Aucun">–</span>;
  return (
    <span className="flex items-center gap-2 whitespace-nowrap">
      <LogoFamille id={image.famille} taille={16} />
      {famille(image.famille).nom} {image.famille === "windows" ? image.version.replace(/ \d\dH\d$/, "") : image.version}
    </span>
  );
}

const FEMININ = ["Installation"];
const RESULTATS: Record<Issue, [string, string]> = {
  attente: ["en attente", "en attente"],
  encours: ["en cours", "en cours"],
  reussie: ["réussi", "réussie"],
  echec: ["en échec", "en échec"],
  annulee: ["annulé", "annulée"],
  cloturee: ["clos sans résultat", "close sans résultat"],
};

/** La dernière opération menée sur l’appareil, avec le chemin vers son détail. */
function DerniereOperation({ appareil: a, className }: { appareil: Appareil; className?: string }) {
  const { activites } = useMaquette();
  const derniere = activites.find((x) => x.appareil === a.id);
  if (!derniere) return null;
  const operation = derniere.type === "Effacement" || derniere.type === "Test de disque";
  const vers = derniere.type === "Installation" && aUnSuivi(a) ? `/appareils/${a.id}/suivi` : operation && operationEnCours(a) ? `/appareils/${a.id}/operation` : `/appareils/${a.id}/activite`;
  return (
    <a href={lien(vers)} className={cn("block text-sm whitespace-nowrap text-kumo-subtle no-underline hover:underline", className)}>
      {derniere.type} {RESULTATS[derniere.issue][FEMININ.includes(derniere.type) ? 1 : 0]}, {derniere.quand}
    </a>
  );
}

function MenuLigne({ a, surAction }: { a: Appareil; surAction: (nom: NomAction) => void }) {
  const refus = actionsRefusees(a);
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${nomAppareil(a)}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
      <DropdownMenu.Content className="min-w-60">
        <DropdownMenu.LinkItem href={lien(`/appareils/${a.id}`)} icon={EyeIcon}>Voir la fiche</DropdownMenu.LinkItem>
        {aUnSuivi(a) && <DropdownMenu.LinkItem href={lien(`/appareils/${a.id}/suivi`)} icon={ListMagnifyingGlassIcon}>Suivre l’installation</DropdownMenu.LinkItem>}
        {operationEnCours(a) && <DropdownMenu.LinkItem href={lien(`/appareils/${a.id}/operation`)} icon={ListMagnifyingGlassIcon}>{a.etat === "effacement" ? "Suivre l’effacement" : "Suivre le test"}</DropdownMenu.LinkItem>}
        {estInstallable(a) && <DropdownMenu.LinkItem href={lien(`/appareils/${a.id}/installer`)} icon={DownloadSimpleIcon}>Installer un système</DropdownMenu.LinkItem>}
        {!refus.alimentation && (
          <>
            <DropdownMenu.Separator />
            {!refus.autres && <DropdownMenu.Item icon={ArrowClockwiseIcon} onClick={() => surAction("inventaire")}>Refaire l’inventaire…</DropdownMenu.Item>}
            <DropdownMenu.Item icon={PowerIcon} onClick={() => surAction("redemarrer")}>Redémarrer…</DropdownMenu.Item>
          </>
        )}
        <DropdownMenu.Separator />
        <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => surAction("supprimer")}>Supprimer…</DropdownMenu.Item>
      </DropdownMenu.Content>
    </DropdownMenu>
  );
}

function LigneTableau({ appareil: a, choisi, basculer, surAction }: { appareil: Appareil; choisi: boolean; basculer: () => void; surAction: (nom: NomAction) => void }) {
  const Icone = iconeAppareil(a);
  const vers = `/appareils/${a.id}`;
  return (
    <Table.Row
      variant={choisi ? "selected" : "default"}
      className="cursor-pointer"
      onClick={(e) => {
        if (!(e.target as HTMLElement).closest("a,button,input,label,[role=checkbox],[role=menu]")) aller(vers);
      }}
    >
      <Table.CheckCell aria-label={`Sélectionner ${nomAppareil(a)}`} checked={choisi} onCheckedChange={basculer} />
      <Table.Cell>
        <span className="flex items-center gap-3">
          <Cadre><Icone size={18} /></Cadre>
          <span className="min-w-0">
            <a href={lien(vers)} className="block font-medium whitespace-nowrap text-kumo-default no-underline hover:underline">{nomAppareil(a)}</a>
            <span className="block text-sm whitespace-nowrap text-kumo-subtle">{a.nom ? (a.modele ? `${a.marque} ${a.modele}` : <span className="donnee">{a.mac}</span>) : "Sans nom"}</span>
          </span>
        </span>
      </Table.Cell>
      <Table.Cell>
        <Tooltip content={<span className="block max-w-60 text-pretty">{ETATS[a.etat].explication}</span>} render={<span className="inline-flex" />}>
          <BadgeEtat etat={a.etat} />
        </Tooltip>
        <DerniereOperation appareil={a} className="mt-1" />
      </Table.Cell>
      <Table.Cell><SystemeInstalle a={a} /></Table.Cell>
      <Table.Cell>{a.ip ? <span className="donnee">{a.ip}</span> : <span className="text-kumo-subtle">–</span>}</Table.Cell>
      <Table.Cell className="@max-[1040px]:hidden">
        <span className="block whitespace-nowrap text-kumo-subtle" title={a.vuExact}>{a.vu}</span>
        {presence(a) && <span className="mt-1 block max-w-60 text-sm text-pretty text-kumo-default">{presence(a)}</span>}
      </Table.Cell>
      <Table.Cell>
        <span className="flex items-center justify-end gap-1">
          {a.etat === "pret" && <LinkButton href={lien(`${vers}/installer`)} size="sm" variant="secondary" aria-label={`Installer ${nomAppareil(a)}`}>Installer</LinkButton>}
          {aUnSuivi(a) && <LinkButton href={lien(`${vers}/suivi`)} size="sm" variant="secondary" aria-label={`Suivre ${nomAppareil(a)}`}>Suivre</LinkButton>}
          {operationEnCours(a) && <LinkButton href={lien(`${vers}/operation`)} size="sm" variant="secondary" aria-label={`Suivre ${nomAppareil(a)}`}>Suivre</LinkButton>}
          {a.etat === "inconnu" && <LinkButton href={lien(vers)} size="sm" variant="secondary" aria-label={`Vérifier ${nomAppareil(a)}`}>Vérifier</LinkButton>}
          <MenuLigne a={a} surAction={surAction} />
        </span>
      </Table.Cell>
    </Table.Row>
  );
}

function LigneMobile({ appareil: a, surAction }: { appareil: Appareil; surAction: (nom: NomAction) => void }) {
  const Icone = iconeAppareil(a);
  const vers = `/appareils/${a.id}`;
  return (
    <li className="relative flex items-start gap-3 border-t border-kumo-hairline py-3.5 pr-2 pl-4 first:border-t-0">
      <Cadre><Icone size={18} /></Cadre>
      <div className="min-w-0 flex-1">
        <a href={lien(vers)} className="block font-medium text-kumo-default no-underline after:absolute after:inset-0">{nomAppareil(a)}</a>
        <div className="mt-0.5 flex flex-wrap gap-x-2 text-sm text-kumo-subtle">
          {a.nom && a.modele && <span>{a.marque} {a.modele}</span>}
          <span className="donnee">{a.ip ?? a.mac}</span>
        </div>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <BadgeEtat etat={a.etat} />
          {a.etat === "installe" && <span className="text-sm"><SystemeInstalle a={a} /></span>}
        </div>
        <DerniereOperation appareil={a} className="relative z-1 mt-1.5 w-fit" />
        {presence(a) && <div className="mt-1 text-sm text-kumo-subtle">{presence(a)}</div>}
      </div>
      <div className="relative z-1 flex items-center gap-1">
        {a.etat === "pret" && <LinkButton href={lien(`${vers}/installer`)} size="sm" variant="secondary">Installer</LinkButton>}
        {aUnSuivi(a) && <LinkButton href={lien(`${vers}/suivi`)} size="sm" variant="secondary">Suivre</LinkButton>}
        {operationEnCours(a) && <LinkButton href={lien(`${vers}/operation`)} size="sm" variant="secondary">Suivre</LinkButton>}
        {a.etat === "inconnu" && <LinkButton href={lien(vers)} size="sm" variant="secondary">Vérifier</LinkButton>}
        <MenuLigne a={a} surAction={surAction} />
      </div>
    </li>
  );
}

function AucunAppareil({ surAide }: { surAide: () => void }) {
  return (
    <LayerCard>
      <LayerCard.Primary className="px-6 py-14">
        <Empty
          icon={<DesktopTowerIcon size={40} className="text-kumo-subtle" />}
          title="Aucun appareil pour le moment"
          description="Démarrez un ordinateur par le réseau : TWT Deploy le reconnaît, lit son matériel et l’ajoute ici."
          contents={
            <div className="flex flex-wrap justify-center gap-2">
              <Button variant="primary" onClick={surAide}>Voir comment faire</Button>
              <LinkButton href={lien("/appareils?ajouter=1")} variant="secondary">Déclarer un appareil</LinkButton>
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
export const NOM_VALIDE = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/i;

function FenetreAjout({ ouvert, fermer }: { ouvert: boolean; fermer: () => void }) {
  const { appareils } = useMaquette();
  const [mac, setMac] = useState("");
  const [nom, setNom] = useState("");
  const [manuel, setManuel] = useState(false);
  const [essaye, setEssaye] = useState(false);
  const propre = mac.trim().toLowerCase().replaceAll("-", ":");
  const erreurMac = !MAC_VALIDE.test(propre)
    ? "Six groupes de deux caractères, de 0 à 9 et de a à f. Exemple : 02:00:00:00:00:0c"
    : appareils.some((a) => a.mac === propre) ? "Cet appareil est déjà dans la liste." : undefined;
  const erreurNom = nom && !NOM_VALIDE.test(nom) ? "Lettres sans accent, chiffres et tirets seulement. Exemple : atelier-10" : undefined;

  useEffect(() => {
    if (ouvert) return;
    setMac(""); setNom(""); setManuel(false); setEssaye(false);
  }, [ouvert]);

  const ajouter = () => {
    setEssaye(true);
    if (erreurMac || erreurNom) return;
    declarerAppareil(propre, nom);
    fermer();
    annoncer("Appareil déclaré", "Il sera complété dès son premier démarrage par le réseau.");
  };

  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Ajouter un appareil</LayerDialog.Title>
        <LayerDialog.Description>Rien à saisir ici : démarrez l’appareil par le réseau, il s’ajoute tout seul.</LayerDialog.Description>
        <LayerDialog.Body>
          <p className="m-0 text-base text-pretty text-kumo-default">
            Branchez-le par câble, puis allumez-le en appuyant plusieurs fois sur la touche de sa marque. Choisissez ensuite « Network Boot », « PXE » ou « LAN ».
          </p>
          <div className="mt-3 rounded-lg p-4 ring ring-kumo-hairline"><TouchesMarques /></div>
          <Collapsible.Root open={manuel} onOpenChange={setManuel} className="mt-4">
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
                  label="Adresse MAC" placeholder="02:00:00:00:00:0c" value={mac} onChange={(e) => setMac(e.target.value)} className="font-mono" spellCheck={false} autoCapitalize="none"
                  description="Souvent imprimée sur une étiquette de l’appareil."
                  {...(essaye && erreurMac ? { error: erreurMac, "aria-invalid": true } : {})}
                />
                <Input
                  label="Nom" required={false} placeholder="atelier-10" value={nom} onChange={(e) => setNom(e.target.value)} spellCheck={false} autoCapitalize="none"
                  {...(erreurNom ? { error: erreurNom, "aria-invalid": true } : {})}
                />
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
        </LayerDialog.Body>
        {manuel && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action onClick={ajouter}>Déclarer l’appareil</LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
