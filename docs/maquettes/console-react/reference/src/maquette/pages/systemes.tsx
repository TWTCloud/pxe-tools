import { Banner, Button, Collapsible, DropdownMenu, InputGroup, LayerCard, LayerDialog, LinkButton, Loader, Meter, Radio, Select, SensitiveInput, Input, Switch, Toolbar, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, ArrowUpRightIcon, CaretRightIcon, CheckCircleIcon, DotsThreeIcon, DownloadSimpleIcon, EyeIcon, FunnelSimpleIcon, MagnifyingGlassIcon, PlusIcon, ProhibitIcon,
  TrashIcon,
} from "@phosphor-icons/react";
import { useEffect, useState, type ReactNode } from "react";
import { BadgeIssue, Cadre, Confirmation, Details, EnTete, LogoFamille, Page } from "../composants.tsx";
import { CATALOGUE, LOGO_ALPINE, famille, type EntreeCatalogue, type Image } from "../donnees.ts";
import { annoncer, modifier, nomAppareil, nomImage, telecharger, useMaquette } from "../magasin.ts";
import { aller, lien } from "../route.ts";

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
                items={{ tous: "Tous les états", prete: "Prêts", telechargement: "En téléchargement", desactivee: "Désactivés" }} />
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

function EtatImage({ i }: { i: Image }) {
  if (i.etat === "prete") return <span className="flex items-center gap-2 text-sm whitespace-nowrap"><span className="size-2 rounded-full bg-kumo-success" />Prêt</span>;
  if (i.etat === "telechargement") return <span className="flex items-center gap-2 text-sm whitespace-nowrap"><Loader size={13} aria-hidden="true" /><span className="max-sm:sr-only">Téléchargement</span></span>;
  if (i.etat === "desactivee") return <span className="flex items-center gap-2 text-sm whitespace-nowrap text-kumo-subtle"><span className="size-2 rounded-full bg-kumo-fill" />Désactivé</span>;
  return <BadgeIssue issue="echec" />;
}

function CarteImage({ i }: { i: Image }) {
  const { appareils } = useMaquette();
  const [fenetre, setFenetre] = useState<"supprimer" | "usages" | null>(null);
  const utilisateurs = appareils.filter((a) => a.image === i.id);
  const occupee = appareils.filter((a) => a.image === i.id && ["programmee", "installation"].includes(a.etat));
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
              <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => setFenetre("supprimer")}>Supprimer…</DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu>
        </LayerCard.Primary>
        <LayerCard.Secondary className={cn("flex min-h-[54px] items-center justify-between gap-4 py-3 text-sm font-normal text-kumo-subtle", i.etat === "telechargement" && "pt-4 pb-6")}>
          {i.etat === "telechargement" ? (
            <Meter label="Téléchargement" value={i.progres ?? 0} customValue={`${i.progres ?? 0} % de ${i.taille}`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />
          ) : (
            <>
              {i.etat === "prete" ? (
                <a href={lien(`/installer?systeme=${i.id}`)} className="inline-flex items-center gap-1 text-kumo-subtle no-underline hover:text-kumo-default hover:underline">Installer sur un appareil <ArrowUpRightIcon size={12} /></a>
              ) : <span>Non proposé à l’installation</span>}
              <span className="chiffres truncate">{i.taille}<span className="max-sm:hidden"> · ajouté {i.ajoutee}</span></span>
            </>
          )}
        </LayerCard.Secondary>
      </LayerCard>
      <Confirmation ouvert={fenetre === "supprimer"} fermer={() => setFenetre(null)} danger bloque={occupee.length > 0} titre={occupee.length > 0 ? `${nomImage(i)} est utilisé` : `Supprimer ${nomImage(i)} ?`} action="Supprimer"
        texte={occupee.length > 0 ? `Impossible pour le moment : ${occupee.map(nomAppareil).join(" et ")} ${occupee.length > 1 ? "l’attendent" : "l’attend"} pour son installation.` : `Libère ${i.taille}. Les appareils déjà installés ne sont pas touchés. Vous pourrez le télécharger à nouveau.`}
        surAction={() => { modifier((e) => ({ images: e.images.filter((x) => x.id !== i.id) })); annoncer("Système supprimé", nomImage(i)); }} />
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
  const { images } = useMaquette();
  const [auto, setAuto] = useState(true);
  const [rythme, setRythme] = useState("semaine");
  const [dossier, setDossier] = useState(false);
  const total = images.filter((i) => i.etat !== "telechargement").reduce((t, i) => t + (i.taille.endsWith("Go") ? Number.parseFloat(i.taille.replace(",", ".")) : Number.parseFloat(i.taille) / 1000), 0);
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
      <Bloc titre="Mise à jour du catalogue" fin={<Switch aria-label="Mettre à jour le catalogue automatiquement" size="sm" checked={auto} onCheckedChange={(v) => { setAuto(v); annoncer(v ? "Mise à jour automatique activée" : "Mise à jour automatique désactivée"); }} />}>
        PXE Tools cherche seul les nouvelles versions. Il ne les télécharge pas sans vous.
        <div className="mt-3 flex items-center justify-between gap-3">
          <Select aria-label="Fréquence" size="sm" disabled={!auto} value={rythme} onValueChange={(v) => setRythme(String(v))} items={{ jour: "Chaque jour", semaine: "Chaque semaine", mois: "Tous les 30 jours" }} />
          <Button size="sm" variant="secondary" onClick={() => annoncer("Catalogue à jour", "Aucune nouvelle version.")}>Chercher maintenant</Button>
        </div>
      </Bloc>
      <Bloc titre="Place occupée">
        <Details className="mt-1" lignes={[
          { libelle: "Systèmes", valeur: `${total.toLocaleString("fr-FR", { maximumFractionDigits: 1 })} Go` },
        ]} />
      </Bloc>
      <Bloc titre="Dossier d’import">
        Vous avez déjà un fichier ISO ? Déposez-le dans ce dossier du serveur, puis ajoutez-le depuis le catalogue.
        <div className="mt-3 flex flex-wrap items-center justify-between gap-3">
          <span className="donnee text-kumo-default">/srv/pxe-tools/inbox</span>
          <Button size="sm" variant="secondary" onClick={() => setDossier(true)}>Changer…</Button>
        </div>
      </Bloc>
      <Bloc titre="Système de service" fin={<span className="flex items-center gap-2 text-sm text-kumo-default"><span className="size-2 rounded-full bg-kumo-success" />À jour</span>}>
        <span className="flex gap-3">
          <img src={LOGO_ALPINE} alt="" className="eclaircir mt-0.5 size-5 shrink-0" />
          <span>Un petit Alpine Linux, envoyé aux appareils pour lire leur matériel, les dépanner ou effacer un disque. PXE Tools s’en occupe seul.</span>
        </span>
      </Bloc>
      <FenetreDossier ouvert={dossier} fermer={() => setDossier(false)} />
    </aside>
  );
}

function FenetreDossier({ ouvert, fermer }: { ouvert: boolean; fermer: () => void }) {
  const [chemin, setChemin] = useState("/srv/pxe-tools/inbox");
  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Changer le dossier d’import</LayerDialog.Title>
        <LayerDialog.Description>PXE Tools y cherche les fichiers ISO que vous déposez vous-même. Choisissez un disque du serveur avec assez de place.</LayerDialog.Description>
        <LayerDialog.Body>
          <Input label="Dossier sur le serveur" className="font-mono" value={chemin} onChange={(e) => setChemin(e.target.value)} spellCheck={false} {...(chemin.startsWith("/") ? {} : { error: "Le chemin commence par une barre oblique : /srv/images", "aria-invalid": true })} />
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action disabled={!chemin.startsWith("/")} onClick={() => { fermer(); annoncer("Dossier enregistré", chemin); }}>Enregistrer</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}

/* ------------------------------------------------------------------- Catalogue */

export function Catalogue() {
  const { images } = useMaquette();
  const [demande, setDemande] = useState<{ e: EntreeCatalogue; version: string; taille: string } | null>(null);

  const ajouter = (e: EntreeCatalogue, version: string, taille: string, precision?: string) => {
    if (e.besoin) { setDemande({ e, version, taille }); return; }
    lancer(e, version, taille, precision);
  };
  const lancer = (e: EntreeCatalogue, version: string, taille: string, precision?: string) => {
    telecharger({ id: `${e.famille}-${version}`, famille: e.famille, version, ...(precision ? { precision } : {}), architecture: "Intel / AMD 64 bits", taille, etat: "telechargement", progres: 0, ajoutee: "à l’instant", utilisations: 0 });
    annoncer("Téléchargement lancé", `${famille(e.famille).nom} ${version}, ${taille}. Vous pouvez quitter cette page.`, "info");
  };

  return (
    <Page className="max-w-[1000px]">
      <EnTete
        titre="Catalogue" texte="Choisissez un système : PXE Tools le télécharge chez son éditeur et le garde sur ce serveur."
        actions={<Button variant="secondary" icon={ArrowClockwiseIcon} onClick={() => annoncer("Catalogue à jour", "Aucune nouvelle version.")}>Actualiser</Button>}
      />
      <LayerCard>
        <LayerCard.Primary className="gap-0 overflow-hidden p-0">
          <ul className="m-0 list-none p-0">
            {CATALOGUE.map((e) => <LigneCatalogue key={e.famille} e={e} images={images} ajouter={ajouter} />)}
          </ul>
        </LayerCard.Primary>
        <LayerCard.Secondary className="min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">Dernière vérification hier à 04:00. Architecture : Intel / AMD 64 bits.</LayerCard.Secondary>
      </LayerCard>
      <FenetreSource demande={demande} fermer={() => setDemande(null)} valider={(d) => lancer(d.e, d.version, d.taille)} />
    </Page>
  );
}

function BoutonVersion({ e, version, taille, precision, images, ajouter, principal }: { e: EntreeCatalogue; version: string; taille: string; precision?: string | undefined; images: Image[]; ajouter: (e: EntreeCatalogue, v: string, t: string, p?: string) => void; principal?: boolean }) {
  const image = images.find((i) => i.famille === e.famille && i.version === version);
  if (image?.etat === "telechargement") return <span className="chiffres flex h-8 items-center justify-end gap-2 text-sm text-kumo-default"><Loader size={13} aria-hidden="true" />{image.progres} %</span>;
  if (image) return <span className="flex h-8 items-center justify-end gap-1.5 text-sm text-kumo-subtle"><CheckCircleIcon size={15} weight="fill" className="text-kumo-success" />Sur ce serveur</span>;
  return (
    <Button size={principal ? "base" : "sm"} variant="secondary" icon={e.besoin ? PlusIcon : DownloadSimpleIcon} aria-label={`${e.besoin ? "Ajouter" : "Télécharger"} ${famille(e.famille).nom} ${version}`} onClick={() => ajouter(e, version, taille, precision)}>
      {e.besoin ? "Ajouter…" : "Télécharger"}
    </Button>
  );
}

function LigneCatalogue({ e, images, ajouter }: { e: EntreeCatalogue; images: Image[]; ajouter: (e: EntreeCatalogue, v: string, t: string, p?: string) => void }) {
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
              <span className="chiffres text-sm text-kumo-subtle">{e.recommandee.version} · {e.recommandee.taille}</span>
            </div>
            <p className="m-0 text-base text-pretty text-kumo-subtle">{f.usage}</p>
            {e.autres.length > 0 && (
              <Collapsible.Trigger render={<button type="button" className="mt-1 -ml-1 inline-flex h-7 cursor-pointer items-center gap-1.5 rounded px-1 text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"><CaretRightIcon size={11} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{e.autres.length > 1 ? "Autres versions" : "Autre version"}</button>} />
            )}
          </div>
          <div className="shrink-0 max-sm:pl-15"><BoutonVersion e={e} version={e.recommandee.version} taille={e.recommandee.taille} precision={e.recommandee.precision} images={images} ajouter={ajouter} principal /></div>
        </div>
        <Collapsible.Panel>
          <ul className="m-0 list-none border-t border-kumo-hairline bg-kumo-elevated py-1 pr-4 pl-4 sm:pl-[76px]">
            {e.autres.map((v) => (
              <li key={v.version} className="flex items-center gap-4 border-t border-kumo-hairline py-2 first:border-t-0">
                <span className="min-w-0 flex-1 text-base"><span className="font-medium">{f.nom} {v.version}</span> <span className="text-sm text-kumo-subtle">{v.precision}, {v.taille}</span></span>
                <BoutonVersion e={e} version={v.version} taille={v.taille} precision={v.precision.split(",")[0]} images={images} ajouter={ajouter} />
              </li>
            ))}
          </ul>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}

type DemandeSource = { e: EntreeCatalogue; version: string; taille: string };

/** Windows et Red Hat ne se téléchargent pas librement : la personne fournit le fichier ou son accès. */
function FenetreSource({ demande, fermer, valider }: { demande: DemandeSource | null; fermer: () => void; valider: (d: DemandeSource) => void }) {
  const [garde, setGarde] = useState(demande);
  const [source, setSource] = useState("envoi");
  const [fichier, setFichier] = useState("");
  const [jeton, setJeton] = useState("");
  const [empreinte, setEmpreinte] = useState("");
  useEffect(() => {
    if (!demande) return;
    setGarde(demande); setSource(demande.e.besoin === "compte-redhat" ? "jeton" : "envoi"); setFichier(""); setJeton(""); setEmpreinte("");
  }, [demande]);
  if (!garde) return null;
  const redhat = garde.e.besoin === "compte-redhat";
  const pret = source === "jeton" ? jeton.length > 8 : source === "envoi" ? fichier !== "" : fichier.startsWith("/");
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
              <Radio.Item value="envoi" label="Sur cet ordinateur" />
              <Radio.Item value="serveur" label="Déjà sur le serveur PXE Tools" />
            </Radio.Group>
            {source === "jeton" && <SensitiveInput label="Jeton d’accès Red Hat" value={jeton} onValueChange={setJeton} description="Il se crée sur le portail client de Red Hat. PXE Tools ne vous le remontrera pas." />}
            {source === "envoi" && (
              <button type="button" onClick={() => setFichier(redhat ? "rhel-9.9-x86_64-dvd.iso" : "Win11_25H2_French_x64.iso")} className="flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-kumo-line px-4 text-base text-kumo-subtle hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
                {fichier ? <><span className="font-medium text-kumo-default">{fichier}</span><span className="text-sm">{garde.taille}. Cliquez pour en choisir un autre.</span></> : <><span className="font-medium text-kumo-default">Choisir le fichier ISO</span><span className="text-sm">ou déposez-le ici</span></>}
              </button>
            )}
            {source === "serveur" && (
              <>
                <Input label="Chemin du fichier" className="font-mono" placeholder={redhat ? "/srv/iso/rhel-9.9-x86_64-dvd.iso" : "/srv/iso/windows-11.iso"} value={fichier} onChange={(e) => setFichier(e.target.value)} spellCheck={false} />
                <Input label="Empreinte SHA-256" required={false} className="font-mono" value={empreinte} onChange={(e) => setEmpreinte(e.target.value)} spellCheck={false} description="Permet de vérifier que le fichier n’est pas abîmé." />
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
