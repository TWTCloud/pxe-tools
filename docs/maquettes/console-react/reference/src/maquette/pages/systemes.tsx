import { Button, DropdownMenu, InputGroup, LayerCard, LayerDialog, LinkButton, Loader, Meter, Select, Switch, Toolbar, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, ArrowUpRightIcon, CheckCircleIcon, DotsThreeIcon, EyeIcon, FunnelSimpleIcon, MagnifyingGlassIcon, PlusIcon, ProhibitIcon,
  TrashIcon,
} from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { BadgeIssue, Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { LOGO_ALPINE, serieImage, type Appareil, type Image, type Modele } from "../donnees.ts";
import { annoncer, modifier, nomAppareil, nomImage, supprimerImage, telecharger, useMaquette } from "../magasin.ts";
import { aller, lien } from "../route.ts";
import { DOSSIER_IMPORT, FenetreStockage } from "./stockage.tsx";

/** Le moteur ne sait désactiver, relancer et supprimer que ces images. Les médias Windows, Red Hat et Proxmox VE restent. */
const gerable = (i: Image) => !["windows", "rhel", "proxmox"].includes(i.famille);
const occupee = (i: Image) => ["attente", "telechargement", "preparation", "suppression"].includes(i.etat);

/** Une autre image prête, de même version majeure et de même processeur, peut prendre le relais. */
const relais = (i: Image, images: Image[]) =>
  images.some((x) => x.id !== i.id && x.famille === i.famille && x.architecture === i.architecture && x.etat === "prete" && serieImage(x) === serieImage(i));

const modelesDe = (i: Image, modeles: Modele[]) => modeles.filter((m) => m.famille === i.famille && m.version === serieImage(i));

type Action = "desactiver" | "relancer" | "supprimer";
const VERBES: Record<Action, { bouton: string; participe: string }> = {
  desactiver: { bouton: "Désactiver", participe: "désactivé" }, relancer: { bouton: "Relancer", participe: "retéléchargé" }, supprimer: { bouton: "Supprimer", participe: "supprimé" },
};

/** Pourquoi le moteur refuse, ou rien. Même ordre que lui : opération en cours, secours, puis modèles. */
function refus(i: Image, action: Action, images: Image[], appareils: Appareil[], modeles: Modele[], sansAlpine: boolean): string | null {
  const liste = (a: Appareil[]) => a.map(nomAppareil).join(" et ");
  const attendue = appareils.filter((a) => a.image === i.id && ["programmee", "installation"].includes(a.etat));
  if (attendue.length > 0) return `Impossible pour le moment : ${liste(attendue)} ${attendue.length > 1 ? "l’attendent" : "l’attend"} pour son installation.`;
  // Le moteur garde les images Debian tant qu’une opération de démarrage ou le mode récupération s’en sert.
  const operation = i.famille === "debian" && i.architecture === "Intel / AMD 64 bits"
    ? appareils.filter((a) => a.secours || ["inventaire", "effacement", "diagnostic"].includes(a.etat)) : [];
  if (operation.length > 0) return `Impossible pour le moment : ${liste(operation)} ${operation.length > 1 ? "s’en servent" : "s’en sert"} (inventaire, effacement, test ou récupération).`;
  const autreDebian = images.some((x) => x.id !== i.id && x.famille === "debian" && x.architecture === i.architecture && x.etat === "prete");
  if (sansAlpine && i.famille === "debian" && i.etat === "prete" && !autreDebian) return "Le système de service n’est pas prêt : cette image est la dernière à pouvoir lire le matériel des appareils et les dépanner. Préparez le système de service, ou téléchargez un autre Debian pour le même processeur.";
  const servis = action === "supprimer" && !relais(i, images) ? modelesDe(i, modeles) : [];
  if (servis.length === 1) return `Le modèle « ${servis[0]?.nom} » n’a pas d’autre image. Changez sa version, ou téléchargez une autre image de la même version.`;
  if (servis.length > 1) return `Les modèles « ${servis.map((m) => m.nom).join(" », « ")} » n’ont pas d’autre image. Changez leur version, ou téléchargez une autre image de la même version.`;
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
                items={{ tous: "Tous les états", prete: "Prêts", attente: "En attente", telechargement: "En téléchargement", preparation: "En préparation", echec: "En échec", desactivee: "Désactivés", manquant: "Fichiers manquants" }} />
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
  manquant: { libelle: "Incomplet", point: "bg-kumo-warning" },
  attente: { libelle: "En attente" },
  telechargement: { libelle: "Téléchargement" },
  preparation: { libelle: "Préparation" },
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

const lienDiscret = "inline-flex shrink-0 items-center gap-1 text-kumo-subtle no-underline hover:text-kumo-default hover:underline";

/** La ligne du bas : ce qui se passe, ou ce qu’on peut faire. */
function PiedImage({ i, relancer }: { i: Image; relancer: () => void }) {
  if (i.etat === "telechargement") return <Meter label={i.famille === "proxmox" ? "Téléchargement et préparation" : "Téléchargement"} value={i.progres ?? 0} customValue={`${i.progres ?? 0} %`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />;
  if (i.etat === "echec" || i.etat === "manquant") return (
    <>
      <span className="min-w-0 text-pretty">{i.erreur ?? "Ses fichiers ne sont plus sur le serveur. Il n’est plus proposé à l’installation."}</span>
      {i.famille === "rhel" || i.famille === "windows"
        ? <LinkButton size="sm" variant="secondary" href={lien("/systemes/catalogue")}>Recommencer</LinkButton>
        : <Button size="sm" variant="secondary" onClick={relancer}>{i.famille === "proxmox" ? "Préparer de nouveau" : "Relancer"}</Button>}
    </>
  );
  if (i.etat === "preparation") return <><span className="min-w-0 text-pretty">{i.erreur}</span><a href={lien("/activite/serveur")} className={lienDiscret}>Voir la tâche</a></>;
  if (i.etat === "attente") return <span>Le téléchargement commencera sous peu.</span>;
  if (i.etat !== "prete") return <span>Non proposé à l’installation.</span>;
  return (
    <>
      <a href={lien(`/installer?systeme=${i.id}`)} className={lienDiscret}>Installer sur un appareil <ArrowUpRightIcon size={12} /></a>
      {i.editions ? <span>{i.editions.length} éditions</span>
        : gerable(i) && <span className="chiffres truncate">{i.taille && <>{i.taille}<span className="max-sm:hidden"> · </span></>}<span className={cn(i.taille && "max-sm:hidden")}>ajouté {i.ajoutee}</span></span>}
    </>
  );
}

function CarteImage({ i }: { i: Image }) {
  const { appareils, images, modeles, montrer } = useMaquette();
  const [fenetre, setFenetre] = useState<Action | "usages" | "editions" | null>(null);
  const [action, setAction] = useState<Action>("supprimer");
  const refuse = (a: Action) => refus(i, a, images, appareils, modeles, montrer.includes("alpine") || montrer.includes("service-echec"));
  const blocage = refuse(action);
  const changer = (etat: Image["etat"]) => modifier((e) => ({ images: e.images.map((x) => (x.id === i.id ? { ...x, etat } : x)) }));
  const relancer = () => { const { erreur: _erreur, ...reste } = i; telecharger({ ...reste, progres: 0 }); annoncer("Téléchargement demandé", nomImage(i), "info"); };
  const faire = (a: Action) => {
    if (a === "supprimer") { supprimerImage(i.id); annoncer("Suppression demandée", nomImage(i)); }
    else if (a === "relancer") relancer();
    else { changer("desactivee"); annoncer("Système désactivé", "Il n’est plus proposé à l’installation."); }
  };
  // Un refus s’explique toujours dans une fenêtre ; sans refus, seul ce qui détruit ou coupe demande confirmation.
  const demander = (a: Action) => { if (a === "desactiver" && !refuse(a)) faire(a); else { setAction(a); setFenetre(a); } };
  const menu = gerable(i) ? i.etat !== "suppression" : i.famille === "windows" && i.etat === "prete";

  return (
    <li>
      <LayerCard>
        <LayerCard.Primary className="flex-row items-center gap-4 px-4 py-3.5">
          <LogoFamille id={i.famille} taille={26} className={i.etat === "desactivee" ? "opacity-50 grayscale" : ""} />
          <div className="min-w-0 flex-1">
            <h2 className="m-0 text-pretty text-lg leading-6 font-medium text-kumo-default">{nomImage(i)}</h2>
            <p className="m-0 text-base text-kumo-subtle">{i.precision && !i.editions ? `${i.precision}, ` : ""}{i.architecture}</p>
          </div>
          <EtatImage i={i} />
          {menu && (
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${nomImage(i)}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
              <DropdownMenu.Content className="min-w-56">
                {i.famille === "windows" ? (
                  <>
                    <DropdownMenu.Item icon={EyeIcon} onClick={() => setFenetre("editions")}>Voir les éditions</DropdownMenu.Item>
                    <DropdownMenu.Item icon={PlusIcon} onClick={() => aller("/systemes/modeles?creer=windows")}>Créer un modèle Windows</DropdownMenu.Item>
                  </>
                ) : <DropdownMenu.Item icon={EyeIcon} onClick={() => setFenetre("usages")}>Voir où il est utilisé</DropdownMenu.Item>}
                {gerable(i) && !occupee(i) && (
                  <>
                    {i.etat === "prete" && <DropdownMenu.Item icon={ProhibitIcon} onClick={() => demander("desactiver")}>Désactiver</DropdownMenu.Item>}
                    {i.etat === "desactivee" && <DropdownMenu.Item icon={CheckCircleIcon} onClick={() => { changer("prete"); annoncer("Système activé"); }}>Activer</DropdownMenu.Item>}
                    <DropdownMenu.Item icon={ArrowClockwiseIcon} onClick={() => demander("relancer")}>Relancer le téléchargement</DropdownMenu.Item>
                    <DropdownMenu.Separator />
                    <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => demander("supprimer")}>Supprimer…</DropdownMenu.Item>
                  </>
                )}
              </DropdownMenu.Content>
            </DropdownMenu>
          )}
        </LayerCard.Primary>
        <LayerCard.Secondary className={cn("flex min-h-[54px] items-center justify-between gap-4 py-3 text-sm font-normal text-kumo-subtle", i.etat === "telechargement" && "pt-4 pb-6")}>
          <PiedImage i={i} relancer={() => (refuse("relancer") ? demander("relancer") : relancer())} />
        </LayerCard.Secondary>
      </LayerCard>
      <Confirmation ouvert={fenetre === action} fermer={() => setFenetre(null)} danger={action === "supprimer"} bloque={blocage !== null}
        titre={blocage ? `${nomImage(i)} ne peut pas être ${VERBES[action].participe}` : action === "supprimer" ? `Supprimer ${nomImage(i)} ?` : `Télécharger ${nomImage(i)} de nouveau ?`} action={VERBES[action].bouton}
        texte={blocage ?? (action === "supprimer" ? "Les appareils déjà installés ne sont pas touchés. Ses fichiers sont effacés du serveur en quelques instants. Vous pourrez l’ajouter à nouveau."
          : "Il ne sera plus proposé à l’installation jusqu’à la fin du téléchargement, qui ne s’annule pas.")}
        surAction={() => faire(action)} />
      <FenetreUsages i={i} ouvert={fenetre === "usages"} fermer={() => setFenetre(null)} />
      <LayerDialog.Root open={fenetre === "editions"} onOpenChange={(o) => !o && setFenetre(null)}>
        <LayerDialog.Content closeLabel="Fermer">
          <LayerDialog.Title>Éditions de {nomImage(i)}</LayerDialog.Title>
          <LayerDialog.Description>Un modèle Windows choisit l’une d’elles.</LayerDialog.Description>
          <LayerDialog.Body>
            <ul className="m-0 list-none p-0">{i.editions?.map((e) => <li key={e} className="border-t border-kumo-hairline py-2.5 text-base first:border-t-0">{e}</li>)}</ul>
          </LayerDialog.Body>
        </LayerDialog.Content>
      </LayerDialog.Root>
    </li>
  );
}

/** Ce que l’image permet à un appareil, ou ce qu’il en attend : la console ne sait pas s’il l’a installée. */
const raison = (a: Appareil): string =>
  a.etat === "programmee" || a.etat === "installation" ? "Installation prévue ou en cours" : a.secours ? "Mode récupération" : "Réglé pour ce système";

function FenetreUsages({ i, ouvert, fermer }: { i: Image; ouvert: boolean; fermer: () => void }) {
  const { appareils, modeles } = useMaquette();
  const groupes = [
    { titre: "Modèles d’installation", lignes: modelesDe(i, modeles).map((m) => ({ id: m.id, nom: m.nom, vers: `/systemes/modeles/${m.id}`, fin: m.version })) },
    { titre: "Appareils", lignes: appareils.filter((a) => a.image === i.id).map((a) => ({ id: a.id, nom: nomAppareil(a), vers: `/appareils/${a.id}`, fin: raison(a) })) },
  ].filter((g) => g.lignes.length > 0);
  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Où est utilisé {nomImage(i)} ?</LayerDialog.Title>
        <LayerDialog.Body>
          {groupes.length === 0 ? <p className="m-0 text-base text-kumo-subtle">Aucun modèle ni appareil pour le moment.</p> : (
            <div className="flex flex-col gap-5">
              {groupes.map((g) => (
                <section key={g.titre}>
                  <h3 className="m-0 mb-1 text-sm font-medium text-kumo-subtle">{g.titre}</h3>
                  <ul className="m-0 list-none p-0">
                    {g.lignes.map((l) => (
                      <li key={l.id} className="flex items-center justify-between gap-4 border-t border-kumo-hairline py-2.5 text-base first:border-t-0">
                        <a href={lien(l.vers)} onClick={fermer} className="text-kumo-link">{l.nom}</a>
                        <span className="text-right text-sm text-kumo-subtle">{l.fin}</span>
                      </li>
                    ))}
                  </ul>
                </section>
              ))}
            </div>
          )}
        </LayerDialog.Body>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}

/* ------------------------------------------------------------------ Entretien */

function Bloc({ titre, fin, children }: { titre: string; fin?: ReactNode; children: ReactNode }) {
  return (
    <section className="rounded-xl bg-kumo-base p-4 ring ring-kumo-hairline">
      <div className="flex min-h-6 items-center justify-between gap-3">
        <h2 className="m-0 text-base font-medium">{titre}</h2>
        {fin}
      </div>
      <div className="mt-1.5 text-base text-pretty text-kumo-subtle">{children}</div>
    </section>
  );
}

const ETATS_SERVICE = {
  pret: { libelle: "Prêt", point: "bg-kumo-success" }, absent: { libelle: "Pas encore prêt", point: "bg-kumo-warning" },
  echec: { libelle: "Échec", point: "bg-kumo-danger" }, encours: { libelle: "Préparation en cours", point: "" },
};

function PanneauServeur() {
  const { montrer } = useMaquette();
  const [auto, setAuto] = useState(false);
  const [rythme, setRythme] = useState("semaine");
  const [dossier, setDossier] = useState(DOSSIER_IMPORT);
  const [choixDossier, setChoixDossier] = useState(false);
  const [relance, setRelance] = useState(false);
  const service = relance ? "encours" : montrer.includes("service-echec") ? "echec" : montrer.includes("alpine") ? "absent" : "pret";
  const { libelle, point } = ETATS_SERVICE[service];
  return (
    <aside aria-label="Entretien des systèmes" className="flex shrink-0 flex-col gap-3.5 border-kumo-hairline px-4 pb-8 max-xl:border-t max-xl:pt-6 md:px-8 xl:w-[360px] xl:border-l xl:px-6 xl:pt-8">
      <Bloc titre="Actualisation du catalogue" fin={<Switch aria-label="Actualiser automatiquement le catalogue" size="sm" checked={auto} onCheckedChange={(v) => { setAuto(v); annoncer(v ? "Actualisation automatique activée" : "Actualisation automatique désactivée"); }} />}>
        TWT Deploy peut chercher seul les nouvelles versions. Une image Debian déjà présente, modifiée par son éditeur, est alors retéléchargée.
        <div className="mt-3 flex items-center justify-between gap-3">
          <Select aria-label="Fréquence" size="sm" disabled={!auto} value={rythme} onValueChange={(v) => setRythme(String(v))} items={{ jour: "Chaque jour", semaine: "Chaque semaine", mois: "Tous les 30 jours" }} />
          <Button size="sm" variant="secondary" onClick={() => annoncer("Catalogue à jour", "Aucune nouvelle version.")}>Chercher maintenant</Button>
        </div>
      </Bloc>
      <Bloc titre="Dossier d’import" fin={<Button size="sm" variant="secondary" onClick={() => setChoixDossier(true)}>Changer…</Button>}>
        Vous avez déjà un fichier ISO ? Déposez-le dans ce dossier du serveur, puis ajoutez-le depuis le catalogue.
        <span className="donnee mt-3 block break-all whitespace-normal text-kumo-default">{dossier}</span>
        <a href={lien("/activite/serveur")} className="mt-3 inline-block text-sm text-kumo-link">Voir les dernières préparations</a>
      </Bloc>
      <Bloc titre="Système de service" fin={<span className="flex items-center gap-2 text-sm text-kumo-default">{point ? <span className={cn("size-2 rounded-full", point)} /> : <Loader size={13} aria-hidden="true" />}{libelle}</span>}>
        <span className="flex gap-3">
          <img src={LOGO_ALPINE} alt="" className="eclaircir mt-0.5 size-5 shrink-0" />
          <span>Un petit Alpine Linux, envoyé aux appareils pour lire leur matériel, les dépanner ou effacer un disque. TWT Deploy s’en occupe seul.</span>
        </span>
        {(service === "echec" || service === "absent") && (
          <div className="mt-3 flex items-center gap-4">
            <Button size="sm" variant="secondary" onClick={() => { setRelance(true); annoncer("Préparation demandée", "Pour les processeurs Intel, AMD et ARM.", "info"); }}>{service === "echec" ? "Relancer la préparation" : "Préparer maintenant"}</Button>
            {service === "echec" && <a href={lien("/activite/serveur")} className="text-sm text-kumo-link">Voir la tâche</a>}
          </div>
        )}
      </Bloc>
      <FenetreStockage ouvert={choixDossier} fermer={() => setChoixDossier(false)} dossier={dossier} choisir={setDossier} />
    </aside>
  );
}
