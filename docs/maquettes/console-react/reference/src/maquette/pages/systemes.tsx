import { Banner, Button, Collapsible, DropdownMenu, InputGroup, LayerCard, LayerDialog, LinkButton, Loader, Meter, Radio, Select, SensitiveInput, Input, Switch, Toolbar, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, ArrowUpRightIcon, CaretRightIcon, CheckCircleIcon, DotsThreeIcon, DownloadSimpleIcon, EyeIcon, FunnelSimpleIcon, MagnifyingGlassIcon, PlusIcon, ProhibitIcon,
  TrashIcon,
} from "@phosphor-icons/react";
import { useEffect, useState, type ReactNode } from "react";
import { BadgeIssue, Cadre, Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { CATALOGUE, LOGO_ALPINE, famille, serieImage, type Appareil, type EntreeCatalogue, type Image, type Modele, type VersionCatalogue } from "../donnees.ts";
import { annoncer, modifier, nomAppareil, nomImage, supprimerImage, telecharger, useMaquette } from "../magasin.ts";
import { aller, lien } from "../route.ts";

const DOSSIER_IMPORT = "/srv/http/media/inbox";
const enTransfert = (i: Image) => i.etat === "attente" || i.etat === "telechargement";

/** Les modèles que cette image est seule à pouvoir servir : le moteur refuse alors de la supprimer. */
function modelesServis(i: Image, images: Image[], modeles: Modele[]): Modele[] {
  const s = serieImage(i);
  if (!s || i.etat !== "prete" || images.some((x) => x.id !== i.id && x.famille === i.famille && x.architecture === i.architecture && x.etat === "prete" && serieImage(x) === s)) return [];
  return modeles.filter((m) => m.famille === i.famille && m.version === s);
}

/** Pourquoi le moteur refuse de supprimer une image, ou rien. */
function retenue(i: Image, images: Image[], appareils: Appareil[], modeles: Modele[]): string | null {
  if (enTransfert(i)) return "Impossible pendant le téléchargement. Attendez qu’il se termine.";
  const occupee = appareils.filter((a) => a.image === i.id && ["programmee", "installation"].includes(a.etat));
  if (occupee.length > 0) return `Impossible pour le moment : ${occupee.map(nomAppareil).join(" et ")} ${occupee.length > 1 ? "l’attendent" : "l’attend"} pour son installation.`;
  // Le moteur garde les images Debian tant qu’une opération de démarrage ou le mode récupération s’en sert.
  const operation = i.famille === "debian" && i.architecture === "Intel / AMD 64 bits"
    ? appareils.filter((a) => a.secours || ["inventaire", "effacement", "diagnostic"].includes(a.etat)) : [];
  if (operation.length > 0) return `Impossible pour le moment : ${operation.map(nomAppareil).join(" et ")} ${operation.length > 1 ? "s’en servent" : "s’en sert"} (inventaire, effacement, test ou récupération).`;
  const servis = modelesServis(i, images, modeles);
  if (servis.length > 0) return `Impossible : ${servis.length > 1 ? "les modèles" : "le modèle"} « ${servis.map((m) => m.nom).join(" », « ")} » n’${servis.length > 1 ? "ont" : "a"} pas d’autre image. Ajoutez-en une, ou supprimez d’abord le modèle.`;
  return null;
}

/* ------------------------------------------------------------- Sur ce serveur */

export function Systemes() {
  const { images } = useMaquette();
  const [texte, setTexte] = useState("");
  const [etat, setEtat] = useState("tous");
  const visibles = images.filter((i) => (etat === "tous" || i.etat === etat) && nomImage(i).toLowerCase().includes(texte.trim().toLowerCase()));

  return (
    <div className="flex flex-1 flex-col xl:flex-row">
      <Page className="min-w-0 flex-1 xl:mx-0 xl:max-w-none">
        <EnTete
          titre="Systèmes"
          texte="Les systèmes gardés sur ce serveur, prêts à être envoyés aux appareils par le réseau."
          actions={<LinkButton href={lien("/systemes/catalogue")} variant="primary" icon={PlusIcon}>Ajouter un système</LinkButton>}
        />
        <div className="relative mb-4">
          <div aria-hidden="true" className="absolute top-1/2 -right-8 -left-8 h-px bg-kumo-hairline max-md:-right-4 max-md:-left-4" />
          <div className="double-bordure relative">
            <Toolbar className="w-full">
              <Toolbar.InputGroup aria-label="Rechercher un système" className="min-w-0 flex-1">
                <InputGroup.Addon><MagnifyingGlassIcon /></InputGroup.Addon>
                <InputGroup.Input placeholder="Rechercher un système" value={texte} onChange={(e) => setTexte(e.target.value)} />
              </Toolbar.InputGroup>
              <Select aria-label="Filtrer par état" value={etat} onValueChange={(v) => setEtat(String(v))} render={<Toolbar.Button icon={FunnelSimpleIcon} className="max-sm:[&>span]:hidden" />}
                items={{ tous: "Tous les états", prete: "Prêts", attente: "En attente", telechargement: "En téléchargement", desactivee: "Désactivés", manquant: "Fichiers manquants" }} />
              <Toolbar.Button icon={ArrowClockwiseIcon} aria-label="Actualiser la liste" onClick={() => annoncer("Liste à jour", undefined, "default")} />
            </Toolbar>
          </div>
        </div>
        {visibles.length === 0 ? (
          <div className="rounded-xl px-6 py-14 text-center text-base text-kumo-subtle ring ring-kumo-hairline">Aucun système ne correspond.</div>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-3.5 p-0">{visibles.map((i) => <CarteImage key={i.id} i={i} />)}</ul>
        )}
      </Page>
      <PanneauServeur />
    </div>
  );
}

const ETATS_IMAGE: Record<Exclude<Image["etat"], "echec">, { libelle: string; point?: string }> = {
  prete: { libelle: "Prêt", point: "bg-kumo-success" },
  desactivee: { libelle: "Désactivé", point: "bg-kumo-fill" },
  manquant: { libelle: "Fichiers manquants", point: "bg-kumo-warning" },
  attente: { libelle: "En attente" },
  telechargement: { libelle: "Téléchargement" },
  suppression: { libelle: "Suppression en cours" },
};

function EtatImage({ i }: { i: Image }) {
  if (i.etat === "echec") return <BadgeIssue issue="echec" />;
  const { libelle, point } = ETATS_IMAGE[i.etat];
  return (
    <span className={cn("flex items-center gap-2 text-sm whitespace-nowrap", i.etat === "desactivee" && "text-kumo-subtle")}>
      {point ? <span className={cn("size-2 rounded-full", point)} /> : <Loader size={13} aria-hidden="true" />}
      <span className={cn(i.etat === "telechargement" && "max-sm:sr-only")}>{libelle}</span>
    </span>
  );
}

function CarteImage({ i }: { i: Image }) {
  const { appareils, images, modeles } = useMaquette();
  const [fenetre, setFenetre] = useState<"supprimer" | "usages" | null>(null);
  const utilisateurs = appareils.filter((a) => a.image === i.id);
  const blocage = retenue(i, images, appareils, modeles);
  const changer = (etat: Image["etat"]) => modifier((e) => ({ images: e.images.map((x) => (x.id === i.id ? { ...x, etat } : x)) }));

  return (
    <li>
      <LayerCard>
        <LayerCard.Primary className="flex-row items-center gap-4 px-4 py-3.5">
          <LogoFamille id={i.famille} taille={26} className={i.etat === "desactivee" ? "opacity-50 grayscale" : ""} />
          <div className="min-w-0 flex-1">
            <h2 className="m-0 truncate text-lg leading-6 font-medium text-kumo-default">{nomImage(i)}</h2>
            <p className="m-0 truncate text-base text-kumo-subtle">{i.precision ? `${i.precision}, ` : ""}{i.architecture}</p>
          </div>
          <EtatImage i={i} />
          <DropdownMenu>
            <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${nomImage(i)}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
            <DropdownMenu.Content className="min-w-56">
              <DropdownMenu.Item icon={EyeIcon} onClick={() => setFenetre("usages")}>Voir où il est utilisé</DropdownMenu.Item>
              {i.etat === "prete" && <DropdownMenu.Item icon={ProhibitIcon} onClick={() => { changer("desactivee"); annoncer("Système désactivé", "Il n’est plus proposé à l’installation."); }}>Désactiver</DropdownMenu.Item>}
              {i.etat === "desactivee" && <DropdownMenu.Item icon={CheckCircleIcon} onClick={() => { changer("prete"); annoncer("Système activé"); }}>Activer</DropdownMenu.Item>}
              <DropdownMenu.Separator />
              <DropdownMenu.Item icon={TrashIcon} variant="danger" disabled={i.etat === "suppression"} onClick={() => setFenetre("supprimer")}>Supprimer…</DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu>
        </LayerCard.Primary>
        <LayerCard.Secondary className={cn("flex min-h-[54px] items-center justify-between gap-4 py-3 text-sm font-normal text-kumo-subtle", i.etat === "telechargement" && "pt-4 pb-6")}>
          {i.etat === "telechargement" ? (
            <Meter label="Téléchargement" value={i.progres ?? 0} customValue={`${i.progres ?? 0} %`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />
          ) : (
            <>
              {i.etat === "prete" ? (
                <a href={lien(`/installer?systeme=${i.id}`)} className="inline-flex items-center gap-1 text-kumo-subtle no-underline hover:text-kumo-default hover:underline">Installer sur un appareil <ArrowUpRightIcon size={12} /></a>
              ) : <span>{i.etat === "attente" ? "Le téléchargement commencera sous peu" : "Non proposé à l’installation"}</span>}
              <span className="chiffres truncate">{i.taille && <>{i.taille}<span className="max-sm:hidden"> · </span></>}<span className={cn(i.taille && "max-sm:hidden")}>ajouté {i.ajoutee}</span></span>
            </>
          )}
        </LayerCard.Secondary>
      </LayerCard>
      <Confirmation ouvert={fenetre === "supprimer"} fermer={() => setFenetre(null)} danger bloque={blocage !== null} titre={blocage ? `${nomImage(i)} ne peut pas être supprimé` : `Supprimer ${nomImage(i)} ?`} action="Supprimer"
        texte={blocage ?? `Les appareils déjà installés ne sont pas touchés. Ses fichiers sont effacés du serveur en quelques instants. Vous pourrez l’ajouter à nouveau.`}
        surAction={() => { supprimerImage(i.id); annoncer("Suppression demandée", nomImage(i)); }} />
      <LayerDialog.Root open={fenetre === "usages"} onOpenChange={(o) => !o && setFenetre(null)}>
        <LayerDialog.Content closeLabel="Fermer">
          <LayerDialog.Title>Où est utilisé {nomImage(i)} ?</LayerDialog.Title>
          <LayerDialog.Body>
            {utilisateurs.length === 0 ? <p className="m-0 text-base text-kumo-subtle">Aucun appareil pour le moment.</p> : (
              <ul className="m-0 list-none p-0">
                {utilisateurs.map((a) => (
                  <li key={a.id} className="flex items-center justify-between gap-4 border-t border-kumo-hairline py-2.5 text-base first:border-t-0">
                    <a href={lien(`/appareils/${a.id}`)} onClick={() => setFenetre(null)} className="text-kumo-link">{nomAppareil(a)}</a>
                    <span className="text-sm text-kumo-subtle">{a.etat === "installe" ? "Installé" : a.etat === "programmee" ? "Installation programmée" : a.etat === "echec" ? "Installation en échec" : "Installation en cours"}</span>
                  </li>
                ))}
              </ul>
            )}
          </LayerDialog.Body>
        </LayerDialog.Content>
      </LayerDialog.Root>
    </li>
  );
}

function PanneauServeur() {
  const [auto, setAuto] = useState(false);
  const [rythme, setRythme] = useState("semaine");
  const Bloc = ({ titre, fin, children }: { titre: string; fin?: ReactNode; children: ReactNode }) => (
    <section className="rounded-xl bg-kumo-base p-4 ring ring-kumo-hairline">
      <div className="flex min-h-6 items-center justify-between gap-3">
        <h2 className="m-0 text-base font-medium">{titre}</h2>
        {fin}
      </div>
      <div className="mt-1.5 text-base text-pretty text-kumo-subtle">{children}</div>
    </section>
  );
  return (
    <aside aria-label="Entretien des systèmes" className="flex shrink-0 flex-col gap-3.5 border-kumo-hairline px-4 pb-8 max-xl:border-t max-xl:pt-6 md:px-8 xl:w-[360px] xl:border-l xl:px-6 xl:pt-8">
      <Bloc titre="Actualisation du catalogue" fin={<Switch aria-label="Actualiser automatiquement le catalogue" size="sm" checked={auto} onCheckedChange={(v) => { setAuto(v); annoncer(v ? "Actualisation automatique activée" : "Actualisation automatique désactivée"); }} />}>
        PXE Tools peut chercher seul les nouvelles versions. Une image Debian déjà présente, modifiée par son éditeur, est alors retéléchargée.
        <div className="mt-3 flex items-center justify-between gap-3">
          <Select aria-label="Fréquence" size="sm" disabled={!auto} value={rythme} onValueChange={(v) => setRythme(String(v))} items={{ jour: "Chaque jour", semaine: "Chaque semaine", mois: "Tous les 30 jours" }} />
          <Button size="sm" variant="secondary" onClick={() => annoncer("Catalogue à jour", "Aucune nouvelle version.")}>Chercher maintenant</Button>
        </div>
      </Bloc>
      <Bloc titre="Dossier d’import">
        Vous avez déjà un fichier ISO ? Déposez-le dans ce dossier du serveur, puis ajoutez-le depuis le catalogue.
        <span className="donnee mt-3 block break-all text-kumo-default">{DOSSIER_IMPORT}</span>
      </Bloc>
      <Bloc titre="Système de service" fin={<span className="flex items-center gap-2 text-sm text-kumo-default"><span className="size-2 rounded-full bg-kumo-success" />À jour</span>}>
        <span className="flex gap-3">
          <img src={LOGO_ALPINE} alt="" className="eclaircir mt-0.5 size-5 shrink-0" />
          <span>Un petit Alpine Linux, envoyé aux appareils pour lire leur matériel, les dépanner ou effacer un disque. PXE Tools s’en occupe seul.</span>
        </span>
      </Bloc>
    </aside>
  );
}

/* ------------------------------------------------------------------- Catalogue */

type Architecture = "Intel / AMD 64 bits" | "ARM 64 bits";
type Ajouter = (e: EntreeCatalogue, v: VersionCatalogue) => void;

export function Catalogue() {
  const { images } = useMaquette();
  const [architecture, setArchitecture] = useState<Architecture>("Intel / AMD 64 bits");
  const [demande, setDemande] = useState<DemandeSource | null>(null);
  const arm = architecture === "ARM 64 bits";
  const entrees = arm ? CATALOGUE.filter((e) => e.famille !== "windows") : CATALOGUE;

  const lancer: Ajouter = (e, v) => {
    const precision = v.precision?.split(",")[0];
    telecharger({ id: `${e.famille}-${v.version}${arm ? "-arm64" : ""}`, famille: e.famille, version: v.version, ...(precision ? { precision } : {}), architecture, taille: v.taille ?? "", etat: "attente", progres: 0, ajoutee: "à l’instant", utilisations: 0 });
    annoncer("Téléchargement demandé", `${famille(e.famille).nom} ${v.version}. Vous pouvez quitter cette page.`, "info");
  };
  const ajouter: Ajouter = (e, v) => {
    if (e.besoin && !v.libre) { setDemande({ e, v }); return; }
    lancer(e, v);
  };

  return (
    <Page className="max-w-[1000px]">
      <EnTete
        titre="Catalogue" texte="Choisissez un système : PXE Tools le télécharge chez son éditeur et le garde sur ce serveur."
        actions={<>
          <Select aria-label="Processeur des appareils" value={architecture} onValueChange={(v) => setArchitecture(v as Architecture)} items={{ "Intel / AMD 64 bits": "Intel / AMD 64 bits", "ARM 64 bits": "ARM 64 bits" }} />
          <Button variant="secondary" icon={ArrowClockwiseIcon} onClick={() => annoncer("Catalogue à jour", "Aucune nouvelle version.")}>Actualiser</Button>
        </>}
      />
      <LayerCard>
        <LayerCard.Primary className="gap-0 overflow-hidden p-0">
          <ul className="m-0 list-none p-0">
            {entrees.map((e) => <LigneCatalogue key={e.famille} e={e} images={images.filter((i) => i.architecture === architecture)} ajouter={ajouter} />)}
          </ul>
        </LayerCard.Primary>
        <LayerCard.Secondary className="min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">Dernière vérification hier à 04:00.</LayerCard.Secondary>
      </LayerCard>
      <FenetreSource demande={demande} fermer={() => setDemande(null)} valider={(d) => lancer(d.e, d.v)} />
    </Page>
  );
}

function BoutonVersion({ e, v, images, ajouter, principal }: { e: EntreeCatalogue; v: VersionCatalogue; images: Image[]; ajouter: Ajouter; principal?: boolean }) {
  const image = images.find((i) => i.famille === e.famille && i.version === v.version);
  if (image?.etat === "telechargement") return <span className="chiffres flex h-8 items-center justify-end gap-2 text-sm text-kumo-default"><Loader size={13} aria-hidden="true" />{image.progres} %</span>;
  if (image?.etat === "attente") return <span className="flex h-8 items-center justify-end gap-2 text-sm text-kumo-subtle"><Loader size={13} aria-hidden="true" />En attente</span>;
  if (image?.etat === "suppression") return <span className="flex h-8 items-center justify-end text-sm text-kumo-subtle">Suppression en cours</span>;
  if (image && image.etat !== "echec" && image.etat !== "manquant") return <span className="flex h-8 items-center justify-end gap-1.5 text-sm text-kumo-subtle"><CheckCircleIcon size={15} weight="fill" className="text-kumo-success" />Sur ce serveur</span>;
  const demande = Boolean(e.besoin) && !v.libre;
  return (
    <Button size={principal ? "base" : "sm"} variant="secondary" icon={demande ? PlusIcon : DownloadSimpleIcon} aria-label={`${demande ? "Ajouter" : "Télécharger"} ${famille(e.famille).nom} ${v.version}`} onClick={() => ajouter(e, v)}>
      {demande ? "Ajouter…" : "Télécharger"}
    </Button>
  );
}

function LigneCatalogue({ e, images, ajouter }: { e: EntreeCatalogue; images: Image[]; ajouter: Ajouter }) {
  const [ouvert, setOuvert] = useState(false);
  const f = famille(e.famille);
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
        <div className="flex items-start gap-x-4 gap-y-3 px-4 py-4 max-sm:flex-wrap sm:items-center">
          <Cadre taille="lg"><LogoFamille id={e.famille} taille={24} /></Cadre>
          <div className="min-w-0 flex-1 max-sm:basis-[calc(100%-60px)]">
            <div className="flex flex-wrap items-baseline gap-x-2">
              <h2 className="m-0 text-lg leading-6 font-medium">{f.nom}</h2>
              <span className="chiffres text-sm text-kumo-subtle">{[e.recommandee.version, e.recommandee.taille].filter(Boolean).join(" · ")}</span>
            </div>
            <p className="m-0 text-base text-pretty text-kumo-subtle">{f.usage}</p>
            {e.famille === "proxmox" && <p className="m-0 text-sm text-pretty text-kumo-subtle">Le démarrage par le réseau doit être actif. Prévoyez 8 Go libres sur ce serveur.</p>}
            {e.autres.length > 0 && (
              <Collapsible.Trigger render={<button type="button" className="mt-1 -ml-1 inline-flex h-7 cursor-pointer items-center gap-1.5 rounded px-1 text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"><CaretRightIcon size={11} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{e.autres.length > 1 ? "Autres versions" : "Autre version"}</button>} />
            )}
          </div>
          <div className="shrink-0 max-sm:pl-15"><BoutonVersion e={e} v={e.recommandee} images={images} ajouter={ajouter} principal /></div>
        </div>
        <Collapsible.Panel>
          <ul className="m-0 list-none border-t border-kumo-hairline bg-kumo-elevated py-1 pr-4 pl-4 sm:pl-[76px]">
            {e.autres.map((v) => (
              <li key={v.version} className="flex items-center gap-4 border-t border-kumo-hairline py-2 first:border-t-0">
                <span className="min-w-0 flex-1 text-base"><span className="font-medium">{f.nom} {v.version}</span> <span className="text-sm text-kumo-subtle">{[v.precision, v.taille].filter(Boolean).join(", ")}</span></span>
                <BoutonVersion e={e} v={v} images={images} ajouter={ajouter} />
              </li>
            ))}
          </ul>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}

type DemandeSource = { e: EntreeCatalogue; v: VersionCatalogue };

/** Windows et Red Hat ne se téléchargent pas librement : la personne fournit le fichier ou son accès. */
function FenetreSource({ demande, fermer, valider }: { demande: DemandeSource | null; fermer: () => void; valider: (d: DemandeSource) => void }) {
  const [garde, setGarde] = useState(demande);
  const [source, setSource] = useState("envoi");
  const [fichier, setFichier] = useState("");
  const [jeton, setJeton] = useState("");
  const [empreinte, setEmpreinte] = useState("");
  // La fenêtre reste montée pour son animation de fermeture : le formulaire repart de zéro à chaque ouverture.
  useEffect(() => {
    if (!demande) return;
    setGarde(demande); setSource(demande.e.besoin === "compte-redhat" ? "jeton" : "envoi"); setFichier(""); setJeton(""); setEmpreinte("");
  }, [demande]);
  if (!garde) return null;
  const redhat = garde.e.besoin === "compte-redhat";
  const nomSimple = fichier !== "" && !fichier.includes("/");
  const somme = /^[0-9a-f]{64}$/i.test(empreinte.trim());
  const pret = source === "jeton" ? jeton.length > 8 : source === "envoi" ? fichier !== "" : nomSimple && (redhat || somme);
  return (
    <LayerDialog.Root open={demande !== null} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Ajouter {famille(garde.e.famille).nom}</LayerDialog.Title>
        <LayerDialog.Description>{redhat ? "Red Hat demande un compte. Un compte développeur gratuit suffit." : "Microsoft demande de télécharger Windows depuis son site. Récupérez le fichier ISO, puis donnez-le à PXE Tools."}</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-5">
            {!redhat && <a href="#/systemes/catalogue" onClick={(e) => { e.preventDefault(); annoncer("Maquette", "La page de téléchargement de Microsoft s’ouvrirait dans un nouvel onglet.", "info"); }} className="inline-flex items-center gap-1 self-start text-base text-kumo-link">Ouvrir la page de Microsoft <ArrowUpRightIcon size={13} /></a>}
            <Radio.Group legend={redhat ? "Comment l’obtenir ?" : "Où est le fichier ISO ?"} value={source} onValueChange={(v) => { setSource(String(v)); setFichier(""); }}>
              {redhat && <Radio.Item value="jeton" label="Télécharger avec mon jeton Red Hat (conseillé)" />}
              {!redhat && <Radio.Item value="envoi" label="Sur cet ordinateur" />}
              <Radio.Item value="serveur" label="Déjà sur le serveur PXE Tools" />
            </Radio.Group>
            {source === "jeton" && <SensitiveInput label="Jeton d’accès Red Hat" value={jeton} onValueChange={setJeton} description="Il se crée sur le portail client de Red Hat. PXE Tools ne vous le remontrera pas." />}
            {source === "envoi" && (
              <button type="button" onClick={() => setFichier("Win11_25H2_French_x64.iso")} className="flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-kumo-line px-4 text-base text-kumo-subtle hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
                {fichier ? <><span className="font-medium text-kumo-default">{fichier}</span><span className="text-sm">Cliquez pour en choisir un autre.</span></> : <><span className="font-medium text-kumo-default">Choisir le fichier ISO</span><span className="text-sm">ou déposez-le ici</span></>}
              </button>
            )}
            {source === "serveur" && (
              <>
                <Input label="Nom du fichier dans le dossier d’import" className="font-mono" placeholder={redhat ? "rhel-9.9-x86_64-dvd.iso" : "Win11_25H2_French_x64.iso"} value={fichier} onChange={(e) => setFichier(e.target.value.trim())} spellCheck={false} autoCapitalize="none"
                  {...(fichier.includes("/") ? { error: "Le nom seul, sans dossier.", "aria-invalid": true } : { description: `Déposez-le d’abord dans ${DOSSIER_IMPORT}.` })} />
                {!redhat && <Input label="Empreinte SHA-256" className="font-mono" value={empreinte} onChange={(e) => setEmpreinte(e.target.value)} spellCheck={false}
                  {...(empreinte && !somme ? { error: "64 caractères, de 0 à 9 et de a à f.", "aria-invalid": true } : { description: "Permet de vérifier que le fichier n’est pas abîmé." })} />}
                {redhat && <p className="m-0 text-sm text-kumo-subtle">PXE Tools vérifie lui-même l’empreinte officielle du DVD.</p>}
              </>
            )}
            {!redhat && <Banner size="sm" title="Une licence Windows reste nécessaire pour chaque appareil." />}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action disabled={!pret} onClick={() => { valider(garde); fermer(); aller("/systemes"); }}>{source === "jeton" ? "Télécharger" : "Ajouter"}</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
