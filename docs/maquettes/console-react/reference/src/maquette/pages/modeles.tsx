/** La liste des modèles, et les fenêtres courtes : créer, dupliquer, importer, exporter, supprimer. */
import { Badge, Banner, Button, DropdownMenu, Input, InputArea, LayerCard, LayerDialog, Pagination, Select, SensitiveInput, Table } from "@cloudflare/kumo";
import { CaretDownIcon, CopyIcon, DotsThreeIcon, DownloadSimpleIcon, FileArrowUpIcon, GitBranchIcon, PencilSimpleIcon, PlusIcon, TrashIcon } from "@phosphor-icons/react";
import { useRef, useState } from "react";
import { Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { FAMILLES, famille, serieImage, type Famille, type Image, type Modele } from "../donnees.ts";
import { annoncer, modifier, useMaquette } from "../magasin.ts";
import { enJson, reglagesDe } from "../recette.ts";
import { aller, lien, useRoute } from "../route.ts";

const PAR_PAGE = 50;

/* --------------------------------------------------------------------- Règles */

export const SERIES_DEBIAN: Record<string, string> = {
  "Debian 13": "13, Trixie (conseillé)", "Debian 12": "12, Bookworm", "Debian 11": "11, Bullseye", "Debian 14": "14, Forky (en test)",
};
/** Les éditions trouvées dans les fichiers Windows importés : un modèle Windows en choisit une. */
export const editionsWindows = (images: Image[]) => [...new Set(images.filter((i) => i.etat === "prete").flatMap((i) => i.editions ?? []))];
const versionWindows = (edition: string) => edition.split(" ").slice(0, edition.includes("Server") ? 3 : 2).join(" ");

export interface Saisie { nom: string; famille: Famille; version: string; edition: string; compte: string; courriel: string; mdp: string; mdp2: string }

export const versionDe = (v: Saisie) => (v.famille === "debian" ? v.version : v.famille === "windows" ? versionWindows(v.edition) : `${famille(v.famille).nom} ${v.version}`.trim());

/** `garde` : le modèle a déjà un mot de passe, qu’un champ vide conserve. */
export function erreursSaisie(v: Saisie, garde: boolean, noms: string[]) {
  const windows = v.famille === "windows";
  const proxmox = v.famille === "proxmox";
  return {
    nom: !v.nom.trim() ? "Donnez un nom au modèle. Exemple : Serveur standard" : v.nom.trim().length > 100 ? "100 caractères au plus." : noms.includes(v.nom.trim()) ? "Un autre modèle porte déjà ce nom." : undefined,
    version: v.famille === "debian" || windows || /^(\d+([.-]\d+)*)?$/.test(v.version) ? undefined : "Des chiffres, des points et des tirets. Exemple : 26.04",
    edition: !windows || v.edition ? undefined : "Choisissez une édition.",
    compte: windows || proxmox || (/^[a-z_][a-z0-9_-]{0,31}$/.test(v.compte) && v.compte !== "root") ? undefined : "Minuscules sans accent et chiffres, sauf « root ». Exemple : atelier",
    courriel: !proxmox || (garde && !v.courriel) || /^\S+@\S+\.\S+$/.test(v.courriel) ? undefined : "Proxmox y envoie ses alertes. Exemple : admin@example.com",
    mdp: windows || (garde && !v.mdp) || (v.mdp.length >= 12 && v.mdp.length <= 128) ? undefined : "De 12 à 128 caractères.",
    mdp2: windows || v.mdp === v.mdp2 ? undefined : "Les deux mots de passe sont différents.",
  };
}

export function typeModele(m: Modele): string {
  if (m.historique) return "Ancien format";
  if (m.famille === "windows") return "Windows";
  if (m.famille !== "debian") return "Automatique";
  const r = reglagesDe(m);
  return m.surMesure || r.recette || r.reseau === "cartes" || Object.values(r.options).some(Boolean) ? "Debian sur mesure" : "Debian simple";
}

/** Aucune image prête pour ce modèle. Le moteur ne le vérifie que pour les systèmes qu’il télécharge librement. */
export const sansImage = (m: Modele, images: Image[]) =>
  !m.historique && !["windows", "rhel", "proxmox"].includes(m.famille) && !images.some((i) => i.famille === m.famille && i.etat === "prete" && (m.famille !== "debian" || serieImage(i) === m.version));

const nomsSauf = (modeles: Modele[], id?: string) => modeles.filter((m) => m.id !== id).map((m) => m.nom);

/* ---------------------------------------------------------------------- Liste */

export type Fenetre = "dupliquer" | "exporter" | "supprimer" | null;

export function MenuModele({ m, ouvrir, modifierLien = true }: { m: Modele; ouvrir: (f: Fenetre) => void; modifierLien?: boolean }) {
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={modifierLien ? <Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${m.nom}`}><DotsThreeIcon size={18} weight="bold" /></Button> : <Button variant="secondary">Actions<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
      <DropdownMenu.Content className="min-w-52">
        {modifierLien && <DropdownMenu.Item icon={PencilSimpleIcon} onClick={() => aller(`/systemes/modeles/${m.id}`)}>{m.historique ? "Voir" : "Modifier"}</DropdownMenu.Item>}
        {!m.historique && <DropdownMenu.Item icon={CopyIcon} onClick={() => ouvrir("dupliquer")}>Dupliquer…</DropdownMenu.Item>}
        <DropdownMenu.Item icon={DownloadSimpleIcon} onClick={() => ouvrir("exporter")}>Exporter (JSON)…</DropdownMenu.Item>
        {!m.historique && <DropdownMenu.Item icon={GitBranchIcon} onClick={() => annoncer("Publication demandée", `« ${m.nom} » sera envoyé dans le dépôt Git.`, "info")}>Publier dans Git</DropdownMenu.Item>}
        <DropdownMenu.Separator />
        <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => ouvrir("supprimer")}>Supprimer…</DropdownMenu.Item>
      </DropdownMenu.Content>
    </DropdownMenu>
  );
}

export function FenetresModele({ m, fenetre, fermer, surSuppression }: { m: Modele; fenetre: Fenetre; fermer: () => void; surSuppression?: () => void }) {
  return (
    <>
      <LayerDialog.Root open={fenetre === "dupliquer"} onOpenChange={(o) => !o && fermer()}>{fenetre === "dupliquer" && <Dupliquer m={m} fermer={fermer} />}</LayerDialog.Root>
      <LayerDialog.Root open={fenetre === "exporter"} onOpenChange={(o) => !o && fermer()}>{fenetre === "exporter" && <Exporter m={m} />}</LayerDialog.Root>
      <Confirmation ouvert={fenetre === "supprimer"} fermer={fermer} danger bloque={m.historique ?? false} action="Supprimer"
        titre={m.historique ? `« ${m.nom} » ne peut pas être supprimé` : `Supprimer le modèle « ${m.nom} » ?`}
        texte={m.historique ? `${m.utilisations} appareils dépendent encore de ce modèle d’ancien format. Installez-les avec un autre modèle, puis revenez le supprimer.`
          : "Les appareils déjà installés ou réglés avec lui ne changent pas. Il disparaît aussi du dépôt Git, si un dépôt est réglé."}
        surAction={() => { modifier((e) => ({ modeles: e.modeles.filter((x) => x.id !== m.id) })); annoncer("Modèle supprimé", m.nom); surSuppression?.(); }} />
    </>
  );
}

function Alertes({ m }: { m: Modele }) {
  const { images, montrer } = useMaquette();
  const texte = montrer.includes("git-conflit") && m.id === "standard" ? "Conflit Git" : sansImage(m, images) ? "Aucune image prête" : null;
  return texte ? <Badge variant="warning" appearance="dot" className="rounded-lg whitespace-nowrap">{texte}</Badge> : null;
}

const lienModele = "rounded font-medium text-kumo-default no-underline hover:underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none";

export function Modeles() {
  const { modeles } = useMaquette();
  const { parametres } = useRoute();
  const [creation, setCreation] = useState(parametres.get("creer") !== null);
  const [importation, setImportation] = useState(false);
  const [cible, setCible] = useState<{ m: Modele; fenetre: Fenetre } | null>(null);
  const [page, setPage] = useState(1);
  const visibles = modeles.slice((page - 1) * PAR_PAGE, page * PAR_PAGE);
  const menu = (m: Modele) => <MenuModele m={m} ouvrir={(fenetre) => setCible({ m, fenetre })} />;

  return (
    <Page>
      <EnTete
        titre="Modèles d’installation"
        texte="Des réglages préparés une fois pour toutes : compte, mot de passe, disques, logiciels. Il en faut un pour installer Debian ou Windows ; les autres systèmes peuvent s’en passer."
        actions={
          <>
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="secondary">Importer<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
              <DropdownMenu.Content>
                <DropdownMenu.Item icon={FileArrowUpIcon} onClick={() => setImportation(true)}>Depuis un fichier (JSON)…</DropdownMenu.Item>
                <DropdownMenu.Item icon={GitBranchIcon} onClick={() => annoncer("Synchronisation demandée", "Les modèles du dépôt Git arrivent dans un instant.", "info")}>Synchroniser depuis Git</DropdownMenu.Item>
                <DropdownMenu.Separator />
                <DropdownMenu.Item onClick={() => aller("/reglages/ansible")}>Dépôt Git et Ansible</DropdownMenu.Item>
              </DropdownMenu.Content>
            </DropdownMenu>
            <Button variant="primary" icon={PlusIcon} onClick={() => setCreation(true)}>Créer un modèle</Button>
          </>
        }
      />
      <LayerCard>
        <LayerCard.Primary className="@container gap-0 overflow-hidden p-0">
          {modeles.length === 0 ? <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">Aucun modèle. Il en faut un pour installer Debian ou Windows.</p> : (
            <>
              <Table className="tableau @max-[700px]:hidden">
                <Table.Header variant="compact">
                  <Table.Row><Table.Head>Modèle</Table.Head><Table.Head>Système</Table.Head><Table.Head>Type</Table.Head><Table.Head>Compte créé</Table.Head><Table.Head>Modifié</Table.Head><Table.Head><span className="sr-only">Actions</span></Table.Head></Table.Row>
                </Table.Header>
                <Table.Body>
                  {visibles.map((m) => (
                    <Table.Row key={m.id}>
                      <Table.Cell>
                        <span className="flex flex-wrap items-center gap-x-3 gap-y-1"><a href={lien(`/systemes/modeles/${m.id}`)} className={lienModele}>{m.nom}</a><Alertes m={m} /></span>
                        <span className="block max-w-[440px] text-sm text-pretty text-kumo-subtle">{m.resume}</span>
                      </Table.Cell>
                      <Table.Cell><span className="flex items-center gap-2 whitespace-nowrap"><LogoFamille id={m.famille} taille={16} />{m.version}</span></Table.Cell>
                      <Table.Cell><span className="whitespace-nowrap">{typeModele(m)}</span></Table.Cell>
                      <Table.Cell>{m.compte || <span className="text-kumo-subtle" aria-label="Aucun">–</span>}</Table.Cell>
                      <Table.Cell><span className="whitespace-nowrap text-kumo-subtle">{m.modifie}</span></Table.Cell>
                      <Table.Cell><span className="flex justify-end">{menu(m)}</span></Table.Cell>
                    </Table.Row>
                  ))}
                </Table.Body>
              </Table>
              <ul className="m-0 list-none p-0 @min-[700px]:hidden">
                {visibles.map((m) => (
                  <li key={m.id} className="flex items-start gap-3 border-t border-kumo-hairline py-3.5 pr-2 pl-4 first:border-t-0">
                    <LogoFamille id={m.famille} taille={20} className="mt-0.5" />
                    <div className="min-w-0 flex-1">
                      <a href={lien(`/systemes/modeles/${m.id}`)} className={`${lienModele} text-base`}>{m.nom}</a>
                      <span className="block text-sm text-pretty text-kumo-subtle">{m.resume}</span>
                      <span className="mt-1 block text-sm text-kumo-subtle">{typeModele(m)}, {m.version}{m.compte && `, compte « ${m.compte} »`}</span>
                      <Alertes m={m} />
                    </div>
                    {menu(m)}
                  </li>
                ))}
              </ul>
            </>
          )}
        </LayerCard.Primary>
      </LayerCard>
      {modeles.length > PAR_PAGE && (
        <div className="mt-4">
          <Pagination page={page} setPage={setPage} perPage={PAR_PAGE} totalCount={modeles.length} labels={{ navigation: "Pages", firstPage: "Première page", previousPage: "Page précédente", nextPage: "Page suivante", lastPage: "Dernière page", pageNumber: "Numéro de page" }}>
            <Pagination.Controls />
          </Pagination>
        </div>
      )}
      <LayerDialog.Root open={creation} onOpenChange={setCreation}>{creation && <Creer depart={parametres.get("creer") === "windows" ? "windows" : "debian"} fermer={() => setCreation(false)} />}</LayerDialog.Root>
      <LayerDialog.Root open={importation} onOpenChange={setImportation}>{importation && <Importer fermer={() => setImportation(false)} />}</LayerDialog.Root>
      {cible && <FenetresModele m={cible.m} fenetre={cible.fenetre} fermer={() => setCible({ ...cible, fenetre: null })} />}
    </Page>
  );
}

/* --------------------------------------------------------------------- Champs */

export const enErreur = (e: string | undefined) => (e ? { error: e, "aria-invalid": true } : {});

/** Le système et sa version. Windows demande une édition déjà importée. */
export function ChampsSysteme({ v, changer, erreurs, fige }: { v: Saisie; changer: (c: Partial<Saisie>) => void; erreurs: Partial<ReturnType<typeof erreursSaisie>>; fige?: boolean }) {
  const { images } = useMaquette();
  const editions = editionsWindows(images);
  if (v.edition && !editions.includes(v.edition)) editions.push(v.edition);
  return (
    <>
      {!fige && <Select label="Système" className="w-full" value={v.famille} onValueChange={(x) => changer({ famille: x as Famille, version: x === "debian" ? "Debian 13" : "", edition: "" })} items={Object.fromEntries(FAMILLES.map((f) => [f.id, f.nom]))} />}
      {v.famille === "debian" && <Select label="Version" className="w-full" value={v.version} onValueChange={(x) => changer({ version: String(x) })} items={SERIES_DEBIAN} />}
      {v.famille === "windows" && (editions.length > 0
        ? <Select label="Édition" className="w-full" value={v.edition || null} placeholder="Choisir une édition" onValueChange={(x) => changer({ edition: String(x) })} items={Object.fromEntries(editions.map((e) => [e, e]))} {...(erreurs.edition ? { error: erreurs.edition } : { description: "Celles des fichiers Windows déjà ajoutés à ce serveur." })} />
        : <Banner size="sm" title="Ajoutez d’abord Windows à ce serveur : le modèle choisit l’une de ses éditions." />)}
      {v.famille !== "debian" && v.famille !== "windows" && <Input label="Version (facultatif)" value={v.version} onChange={(e) => changer({ version: e.target.value.trim() })} {...(erreurs.version ? enErreur(erreurs.version) : { description: "Vide : le modèle convient à toutes les versions." })} />}
    </>
  );
}

export function ChampsAcces({ v, changer, erreurs, garde }: { v: Saisie; changer: (c: Partial<Saisie>) => void; erreurs: Partial<ReturnType<typeof erreursSaisie>>; garde: boolean }) {
  if (v.famille === "windows") return null;
  return (
    <>
      {v.famille === "proxmox"
        ? <Input label="Adresse e-mail" type="email" value={v.courriel} onChange={(e) => changer({ courriel: e.target.value.trim() })} placeholder="admin@example.com" autoComplete="off" {...(erreurs.courriel ? enErreur(erreurs.courriel) : { description: garde ? "Laissez vide pour garder l’actuelle." : "Proxmox y envoie ses alertes. Son compte s’appelle toujours « root »." })} />
        : <Input label="Compte à créer" value={v.compte} onChange={(e) => changer({ compte: e.target.value.trim() })} placeholder="atelier" autoCapitalize="none" spellCheck={false} {...(erreurs.compte ? enErreur(erreurs.compte) : { description: "Ce compte pourra administrer l’appareil." })} />}
      <SensitiveInput label={garde ? "Nouveau mot de passe" : "Mot de passe"} value={v.mdp} onValueChange={(mdp) => changer({ mdp })} autoComplete="new-password" {...(erreurs.mdp ? enErreur(erreurs.mdp) : { description: garde ? "Laissez vide pour garder l’actuel." : "12 caractères au minimum." })} />
      {(!garde || v.mdp) && <SensitiveInput label="Le même mot de passe" value={v.mdp2} onValueChange={(mdp2) => changer({ mdp2 })} autoComplete="new-password" {...enErreur(erreurs.mdp2)} />}
    </>
  );
}

/* ------------------------------------------------------------------- Fenêtres */

function Creer({ depart, fermer }: { depart: Famille; fermer: () => void }) {
  const { modeles, images } = useMaquette();
  const [v, setV] = useState<Saisie>({ nom: "", famille: depart, version: depart === "debian" ? "Debian 13" : "", edition: "", compte: "", courriel: "", mdp: "", mdp2: "" });
  const [essaye, setEssaye] = useState(false);
  const changer = (c: Partial<Saisie>) => setV((x) => ({ ...x, ...c }));
  const erreurs = erreursSaisie(v, false, nomsSauf(modeles));
  const montrees: Partial<typeof erreurs> = essaye ? erreurs : {};
  const windows = v.famille === "windows";
  const importer = windows && editionsWindows(images).length === 0;
  const enregistrer = () => {
    if (importer) { aller("/systemes/catalogue"); return; }
    setEssaye(true);
    if (Object.values(erreurs).some(Boolean)) return;
    const id = `m-${Date.now()}`;
    const m: Modele = { id, nom: v.nom.trim(), famille: v.famille, version: versionDe(v), compte: windows ? "" : v.famille === "proxmox" ? "root" : v.compte, resume: windows ? `${v.edition}.` : v.famille === "debian" ? "Disque entier, adresse automatique (DHCP), accès SSH." : "Disque choisi à l’installation, accès SSH.", modifie: "à l’instant", utilisations: 0 };
    modifier((e) => ({ modeles: [...e.modeles, m] }));
    fermer();
    aller(`/systemes/modeles/${id}`);
    annoncer("Modèle créé", "Il est prêt à servir.");
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Créer un modèle</LayerDialog.Title>
      <LayerDialog.Description>{windows ? "Le modèle fixe l’édition de Windows. Le disque et le compte se choisissent au moment d’installer." : v.famille === "debian" ? "L’essentiel suffit pour commencer : disque entier, adresse donnée par votre routeur. Le reste se règle ensuite, si besoin." : "Le compte et son mot de passe. Le disque et le nom se choisissent au moment d’installer."}</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Input label="Nom du modèle" value={v.nom} onChange={(e) => changer({ nom: e.target.value })} placeholder="Serveur standard" {...enErreur(montrees.nom)} />
          <ChampsSysteme v={v} changer={changer} erreurs={montrees} />
          <ChampsAcces v={v} changer={changer} erreurs={montrees} garde={false} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action onClick={enregistrer}>{importer ? "Ouvrir le catalogue" : "Créer le modèle"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

function Dupliquer({ m, fermer }: { m: Modele; fermer: () => void }) {
  const { modeles } = useMaquette();
  const [nom, setNom] = useState(`${m.nom} (copie)`);
  const erreur = !nom.trim() ? "Donnez un nom à la copie." : nom.trim().length > 100 ? "100 caractères au plus." : nomsSauf(modeles).includes(nom.trim()) ? "Un autre modèle porte déjà ce nom." : undefined;
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Dupliquer « {m.nom} »</LayerDialog.Title>
      <LayerDialog.Description>La copie reprend tous les réglages, compte et mot de passe compris.</LayerDialog.Description>
      <LayerDialog.Body><Input label="Nom de la copie" value={nom} onChange={(e) => setNom(e.target.value)} {...enErreur(erreur)} /></LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={Boolean(erreur)} onClick={() => {
          modifier((e) => ({ modeles: [...e.modeles, { ...m, reglages: reglagesDe(m), id: `m-${Date.now()}`, nom: nom.trim(), utilisations: 0, modifie: "à l’instant" }] }));
          fermer();
          annoncer("Modèle dupliqué", nom.trim());
        }}>Dupliquer</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

/** Ni empreinte ni mot de passe chiffré : l’export d’aujourd’hui les contient, le nouveau ne doit pas. */
function sansSecret(m: Modele): string {
  const r = reglagesDe(m);
  const plans = enJson(r);
  const remplis = (o: Record<string, unknown>) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== "" && v !== null && v !== undefined));
  return JSON.stringify(remplis({
    name: m.nom, distro: m.famille, version: m.version, description: r.description, admin_user_login: m.compte,
    ...(m.famille === "debian" ? {
      admin_user_groups: r.groupes, root_login_mode: r.root ? "enabled" : "disabled", admin_user_pubkeys: r.cles, hostname: r.hote, domain: r.domaine,
      network_mode: r.reseau === "fixe" ? "static" : "dhcp", partition_mode: r.recette ? "custom" : "default", partition_custom_json: plans.partition_recipe, pre_wipe_mode: plans.wipe_plan, network: plans.network_plan,
      ansible_role: r.playbook,
    } : {}),
  }), null, 2);
}

function Exporter({ m }: { m: Modele }) {
  const texte = sansSecret(m);
  const enregistrer = () => {
    const adresse = URL.createObjectURL(new Blob([texte], { type: "application/json" }));
    const a = document.createElement("a");
    a.href = adresse;
    a.download = `${m.id}.json`;
    a.click();
    URL.revokeObjectURL(adresse);
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Exporter « {m.nom} »</LayerDialog.Title>
      <LayerDialog.Description>{m.famille === "windows" ? "Pour le garder ou le reprendre sur un autre serveur TWT Deploy." : "Pour le garder ou le reprendre sur un autre serveur TWT Deploy. Le mot de passe n’y figure pas : il sera demandé à l’import."}</LayerDialog.Description>
      <LayerDialog.Body>
        <pre tabIndex={0} aria-label="Contenu du modèle" className="m-0 max-h-80 overflow-y-auto rounded-lg break-all whitespace-pre-wrap bg-kumo-elevated p-3 font-mono text-xs leading-5 ring ring-kumo-hairline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{texte}</pre>
        <div className="mt-3"><Button size="sm" variant="secondary" icon={CopyIcon} onClick={() => { void navigator.clipboard?.writeText(texte); annoncer("Modèle copié"); }}>Copier</Button></div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Fermer">
        <LayerDialog.Action onClick={enregistrer}>Enregistrer le fichier</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

function lireModele(texte: string): { nom: string; famille: Famille; version: string; compte: string } | string {
  if (texte.length > 1024 * 1024) return "1 Mo au plus.";
  try {
    const o = JSON.parse(texte) as Record<string, unknown>;
    if (typeof o !== "object" || o === null || Array.isArray(o)) return "Ce texte n’est pas un modèle.";
    if (typeof o.name !== "string" || !o.name.trim()) return "Ce modèle n’a pas de nom (« name »).";
    const f = FAMILLES.find((x) => x.id === o.distro);
    if (!f) return "Le système de ce modèle (« distro ») est inconnu.";
    return { nom: o.name.trim(), famille: f.id, version: typeof o.version === "string" ? o.version : f.nom, compte: typeof o.admin_user_login === "string" ? o.admin_user_login : "" };
  } catch {
    return "Ce texte n’est pas du JSON valide.";
  }
}

function Importer({ fermer }: { fermer: () => void }) {
  const { modeles } = useMaquette();
  const [texte, setTexte] = useState("");
  const [mdp, setMdp] = useState("");
  const fichier = useRef<HTMLInputElement>(null);
  const lu = texte.trim() ? lireModele(texte) : null;
  const modele = lu && typeof lu !== "string" ? lu : null;
  const existant = modeles.find((m) => m.nom === modele?.nom);
  const secret = modele !== null && modele.famille !== "windows";
  const enregistrer = () => {
    if (!modele) return;
    const m: Modele = { id: existant?.id ?? `m-${Date.now()}`, ...modele, resume: "Importé depuis un fichier.", modifie: "à l’instant", utilisations: existant?.utilisations ?? 0 };
    modifier((e) => ({ modeles: existant ? e.modeles.map((x) => (x.id === m.id ? m : x)) : [...e.modeles, m] }));
    fermer();
    annoncer(existant ? "Modèle remplacé" : "Modèle importé", m.nom);
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Importer un modèle</LayerDialog.Title>
      <LayerDialog.Description>Choisissez un fichier exporté par TWT Deploy, ou collez son contenu.</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <input ref={fichier} type="file" accept="application/json,.json" className="hidden" tabIndex={-1} aria-hidden="true" onChange={(e) => { void e.target.files?.[0]?.text().then(setTexte); }} />
          <Button variant="secondary" icon={FileArrowUpIcon} className="self-start" onClick={() => fichier.current?.click()}>Choisir un fichier</Button>
          <InputArea label="Contenu du modèle (JSON)" className="font-mono" rows={8} value={texte} onChange={(e) => setTexte(e.target.value)} spellCheck={false} {...enErreur(typeof lu === "string" ? lu : undefined)} />
          {existant && <Banner size="sm" variant="alert" title={`« ${existant.nom} » existe déjà : ses réglages seront remplacés.`} />}
          {secret && <SensitiveInput label="Mot de passe du compte" value={mdp} onValueChange={setMdp} autoComplete="new-password" description="Un modèle exporté n’en contient pas. 12 caractères au minimum." />}
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={!modele || (secret && mdp.length < 12)} onClick={enregistrer}>{existant ? "Remplacer" : "Importer"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}
