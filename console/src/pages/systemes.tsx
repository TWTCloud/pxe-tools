import { estProxmox } from "../systemes.ts";
/** Les systèmes gardés sur ce serveur : ce qu’on peut en faire, et leur entretien à côté. */
import { source } from "@donnees";
import { Banner, Button, DropdownMenu, LayerCard, LayerDialog, LinkButton, Loader, Meter, Select, Switch, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, CheckCircleIcon, DotsThreeIcon, EyeIcon, ListIcon, PlusIcon, ProhibitIcon, TrashIcon,
} from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { familleImage, imageSeule, nomProcesseur } from "../api/systemes-prets.ts";
import type { Catalogue, MediaImporte, PreparationMedia, Systeme, Systemes as Bibliotheque, SystemeService, UsagesSysteme } from "../api/types.ts";
import { ChampConfirmation, Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { taille } from "../releve.ts";
import { aller, lien } from "../route.ts";
import { depuis } from "../temps.ts";
import { FenetreStockage } from "./stockage.tsx";

export function Systemes() {
  const moi = useMoi();
  // La liste ne se relit que tant qu’un téléchargement ou une préparation avance.
  const [actif, setActif] = useState(false);
  const { donnees, erreur } = useLecture(source.bibliotheque, actif ? 4000 : undefined);
  if (donnees && donnees.active !== actif) setActif(donnees.active);
  return (
    <div className="flex flex-1 flex-col xl:flex-row">
      <Page className="min-w-0 flex-1 xl:mx-0 xl:max-w-none">
        <EnTete
          titre="Systèmes"
          texte="Les systèmes gardés sur ce serveur, prêts à être envoyés aux appareils par le réseau."
          actions={peut(moi, "images.write") && <LinkButton href={lien("/systemes/catalogue")} variant="primary" icon={PlusIcon}>Ajouter un système</LinkButton>}
        />
        {erreur && <Banner className="mb-4" variant="error" title="La liste n’a pas pu être lue" description={erreur.message} />}
        {donnees ? <VueSystemes donnees={donnees} /> : !erreur && <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>}
      </Page>
      <Entretien />
    </div>
  );
}

export function VueSystemes({ donnees: { images, media, preparations } }: { donnees: Bibliotheque }) {
  if (images.length + media.length + preparations.length === 0)
    return (
      <div className="rounded-xl px-6 py-14 text-center text-base text-kumo-subtle ring ring-kumo-hairline">
        Aucun système sur ce serveur. Ajoutez-en un depuis le catalogue.
      </div>
    );
  return (
    <ul className="m-0 flex list-none flex-col gap-3.5 p-0">
      {preparations.map((p) => <CartePreparation key={p.job} preparation={p} />)}
      {images.map((image) => <CarteImage key={image.id} image={image} />)}
      {media.map((m) => <CarteMedia key={m.key} media={m} />)}
    </ul>
  );
}

const ETATS_IMAGE: Record<Systeme["state"], { libelle: string; point?: string }> = {
  ready: { libelle: "Prêt", point: "bg-kumo-success" },
  disabled: { libelle: "Désactivé", point: "bg-kumo-fill" },
  missing: { libelle: "Incomplet", point: "bg-kumo-warning" },
  failed: { libelle: "Échec", point: "bg-kumo-danger" },
  unavailable: { libelle: "Indisponible", point: "bg-kumo-fill" },
  pending: { libelle: "En attente" },
  downloading: { libelle: "Téléchargement" },
  finalizing: { libelle: "Préparation finale" },
  cancelling: { libelle: "Annulation en cours" },
  cancelled: { libelle: "Téléchargement annulé", point: "bg-kumo-fill" },
  stalled: { libelle: "Transfert sans progression", point: "bg-kumo-danger" },
  deleting: { libelle: "Suppression en cours" },
};

function Etat({ libelle, point }: { libelle: string; point?: string | undefined }) {
  return (
    <span className="flex items-center gap-2 text-sm whitespace-nowrap">
      {point ? <span className={cn("size-2 rounded-full", point)} /> : <Loader size={13} aria-hidden="true" />}
      {libelle}
    </span>
  );
}

function CarteSysteme({ logo, titre, precision, etat, menu, pied }: {
  logo: ReactNode; titre: string; precision: string; etat: ReactNode; menu?: ReactNode; pied: ReactNode;
}) {
  return (
    <li>
      <LayerCard>
        <LayerCard.Primary className="flex-row items-center gap-4 px-4 py-3.5">
          {logo}
          <div className="min-w-0 flex-1">
            <h2 className="m-0 text-pretty text-lg leading-6 font-medium text-kumo-default">{titre}</h2>
            <p className="m-0 text-base text-kumo-subtle">{precision}</p>
          </div>
          {etat}
          {menu}
        </LayerCard.Primary>
        <LayerCard.Secondary className="flex min-h-[54px] flex-wrap items-center justify-between gap-4 py-3 text-sm font-normal text-kumo-subtle">
          {pied}
        </LayerCard.Secondary>
      </LayerCard>
    </li>
  );
}

function Menu({ nom, children }: { nom: string; children: ReactNode }) {
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${nom}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
      <DropdownMenu.Content className="min-w-56">{children}</DropdownMenu.Content>
    </DropdownMenu>
  );
}

type Demande = "desactiver" | "relancer" | "supprimer";
const DEMANDES: Record<Demande, { action: "enable" | "download" | "delete"; bouton: string; participe: string }> = {
  desactiver: { action: "enable", bouton: "Désactiver", participe: "désactivé" },
  relancer: { action: "download", bouton: "Relancer", participe: "retéléchargé" },
  supprimer: { action: "delete", bouton: "Supprimer", participe: "supprimé" },
};

function CarteImage({ image }: { image: Systeme }) {
  const moi = useMoi();
  const [fenetre, setFenetre] = useState<Demande | "usages" | "annuler" | null>(null);
  const [demande, setDemande] = useState<Demande>("supprimer");
  const [relance, setRelance] = useState(false);
  const nom = image.title;
  const actions = image.actions;
  const refus = actions?.[DEMANDES[demande].action].reason ?? null;
  const usages = peut(moi, "presets.read") || peut(moi, "presets.write") || peut(moi, "devices.read");
  const ouvrir = (d: Demande) => {
    setDemande(d);
    setFenetre(d);
  };
  const relancer = () => {
    if (!actions?.download.allowed) return ouvrir("relancer");
    setRelance(true);
    void executer(source.telechargerSysteme(image.id), "Téléchargement demandé", nom).finally(() => setRelance(false));
  };
  const faire = () => {
    const envoi = demande === "supprimer" ? source.supprimerSysteme(image.id)
      : demande === "relancer" ? source.telechargerSysteme(image.id) : source.activerSysteme(image.id, false);
    return envoi.then(() => {
      annoncer(demande === "supprimer" ? "Suppression demandée" : "Téléchargement demandé", nom);
      invalider();
    });
  };
  return (
    <>
      <CarteSysteme
        logo={<LogoFamille id={familleImage(image.distro)} taille={26} className={image.state === "disabled" ? "opacity-50 grayscale" : ""} />}
        titre={nom}
        precision={nomProcesseur(image.arch)}
        etat={<Etat {...(relance ? { libelle: "Relance en cours" } : ETATS_IMAGE[image.state])} />}
        menu={(usages || actions) && (
          <Menu nom={nom}>
            {usages && <DropdownMenu.Item icon={EyeIcon} onClick={() => setFenetre("usages")}>Voir où il est utilisé</DropdownMenu.Item>}
            {actions && (
              <>
                {image.enabled
                  ? <DropdownMenu.Item icon={ProhibitIcon} onClick={() => (actions.enable.allowed ? executer(source.activerSysteme(image.id, false), "Système désactivé", "Il n’est plus proposé à l’installation.") : ouvrir("desactiver"))}>Désactiver</DropdownMenu.Item>
                  : <DropdownMenu.Item icon={CheckCircleIcon} onClick={() => executer(source.activerSysteme(image.id, true), "Système activé", nom)}>Activer</DropdownMenu.Item>}
                <DropdownMenu.Item icon={ArrowClockwiseIcon} onClick={() => ouvrir("relancer")}>Relancer le téléchargement</DropdownMenu.Item>
                <DropdownMenu.Separator />
                <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => ouvrir("supprimer")}>Supprimer…</DropdownMenu.Item>
              </>
            )}
          </Menu>
        )}
        pied={<>
          <PiedImage image={image} relancer={actions && !relance ? relancer : undefined} />
          {image.can_cancel_download && <Button size="sm" variant="secondary" onClick={() => setFenetre("annuler")}>Annuler le téléchargement…</Button>}
        </>}
      />
      <Confirmation
        ouvert={fenetre === "annuler"} fermer={() => setFenetre(null)}
        titre={`Annuler le téléchargement de ${nom} ?`}
        texte="Les fichiers temporaires de ce téléchargement seront supprimés."
        action="Annuler le téléchargement" retour="Fermer"
        surAction={async () => {
          await source.annulerTelechargement(image.id);
          invalider();
        }}
      />
      <Confirmation
        ouvert={fenetre === demande} fermer={() => setFenetre(null)} danger={demande === "supprimer"} bloque={refus !== null}
        titre={refus ? `${nom} ne peut pas être ${DEMANDES[demande].participe}` : demande === "supprimer" ? `Supprimer ${nom} ?` : `Télécharger ${nom} de nouveau ?`}
        action={DEMANDES[demande].bouton}
        texte={refus ?? (demande === "supprimer"
          ? "Les appareils déjà installés ne sont pas touchés. Ses fichiers sont effacés du serveur en quelques instants. Vous pourrez l’ajouter à nouveau."
          : "Il ne sera plus proposé à l’installation pendant le téléchargement.")}
        surAction={faire}
      />
      {fenetre === "usages" && <FenetreUsages source={() => source.usagesSysteme(image.id)} nom={nom} fermer={() => setFenetre(null)} />}
    </>
  );
}

function PiedImage({ image, relancer }: { image: Systeme; relancer: (() => unknown) | undefined }) {
  if (image.state === "downloading")
    return <Meter label="Téléchargement" value={image.progress ?? 0} customValue={`${image.progress ?? 0} %`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />;
  if (image.state === "failed" || image.state === "missing" || image.state === "stalled")
    return (
      <>
        <span className="min-w-0 text-pretty">
          {image.error ?? "Ses fichiers ne sont plus sur le serveur. Il n’est plus proposé à l’installation."}
          {image.state === "stalled" && image.progress !== null && <span className="chiffres"> Arrêté à {image.progress} %.</span>}
        </span>
        {relancer && <Button size="sm" variant="secondary" onClick={() => void relancer()}>{image.state === "stalled" ? "Relancer le téléchargement" : "Relancer"}</Button>}
      </>
    );
  if (image.state === "pending") return <span>Le téléchargement commencera sous peu.</span>;
  if (image.state === "finalizing") return <span>Vérification et préparation de l’image.</span>;
  if (image.state === "cancelling") return <span>Les fichiers temporaires sont en cours de suppression.</span>;
  if (image.state === "deleting") return <span>Ses fichiers sont en cours de suppression.</span>;
  if (image.state !== "ready") return <span>Non proposé à l’installation.</span>;
  return (
    <span className="chiffres truncate">
      {[
        image.size_bytes !== null && taille(image.size_bytes),
        image.downloaded_at !== null && `ajouté ${depuis(image.downloaded_at)}`,
        image.iso_retained === false && "ISO d’installation indisponible",
      ].filter(Boolean).join(" · ")}
    </span>
  );
}

const ETATS_MEDIA: Record<MediaImporte["state"], { libelle: string; point?: string }> = {
  ready: ETATS_IMAGE.ready,
  missing: ETATS_IMAGE.missing,
  deleting: { libelle: "Retrait en cours" },
};

/** Un média importé : contrairement aux images, il ne se désactive pas et ne se retélécharge pas seul. */
export function CarteMedia({ media }: { media: MediaImporte }) {
  const moi = useMoi();
  const [fenetre, setFenetre] = useState<"editions" | "usages" | "retirer" | null>(null);
  const { title: nom, editions } = media;
  const seule = imageSeule(media);
  const usages = peut(moi, "presets.read") || peut(moi, "presets.write") || peut(moi, "devices.read");
  const modele = media.family === "windows" && !seule && media.state === "ready" && peut(moi, "presets.write");
  return (
    <>
      <CarteSysteme
        logo={<LogoFamille id={media.family} taille={26} />}
        titre={nom}
        precision={nomProcesseur(media.arch)}
        etat={<Etat {...(seule && media.state === "ready" ? { libelle: "En réserve", point: "bg-kumo-fill" } : ETATS_MEDIA[media.state])} />}
        menu={(editions.length > 0 || usages || media.delete) && (
          <Menu nom={nom}>
            {editions.length > 0 && <DropdownMenu.Item icon={ListIcon} onClick={() => setFenetre("editions")}>Voir les éditions</DropdownMenu.Item>}
            {usages && <DropdownMenu.Item icon={EyeIcon} onClick={() => setFenetre("usages")}>Voir où il est utilisé</DropdownMenu.Item>}
            {modele && <DropdownMenu.Item icon={PlusIcon} onClick={() => aller("/systemes/modeles?creer=windows")}>Créer un modèle Windows</DropdownMenu.Item>}
            {media.delete && (
              <>
                <DropdownMenu.Separator />
                <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => setFenetre("retirer")}>Retirer…</DropdownMenu.Item>
              </>
            )}
          </Menu>
        )}
        pied={<span className="chiffres min-w-0 text-pretty">{piedMedia(media)}</span>}
      />
      {fenetre === "retirer" && media.delete && <RetraitMedia media={media} refus={media.delete.reason} fermer={() => setFenetre(null)} />}
      {fenetre === "usages" && <FenetreUsages source={() => source.usagesMedia(media.key)} nom={nom} fermer={() => setFenetre(null)} />}
      <LayerDialog.Root open={fenetre === "editions"} onOpenChange={(o) => !o && setFenetre(null)}>
        <LayerDialog.Content closeLabel="Fermer">
          <LayerDialog.Title>Éditions de {nom}</LayerDialog.Title>
          <LayerDialog.Description>Un modèle Windows choisit l’une d’elles.</LayerDialog.Description>
          <LayerDialog.Body>
            <ul className="m-0 list-none p-0">
              {editions.map((e) => <li key={e} className="border-t border-kumo-hairline py-2.5 text-base first:border-t-0">{e}</li>)}
            </ul>
          </LayerDialog.Body>
        </LayerDialog.Content>
      </LayerDialog.Root>
    </>
  );
}

function piedMedia(media: MediaImporte): string {
  if (media.state === "deleting") return "Ses fichiers sont en cours de suppression.";
  if (media.state === "missing") return "Il lui manque des fichiers. Il n’est plus proposé à l’installation.";
  return [
    media.size_bytes !== null && taille(media.size_bytes),
    imageSeule(media) && "attend une archive WinPE",
    media.editions.length > 1 ? `${media.editions.length} éditions` : media.editions[0],
  ].filter(Boolean).join(" · ");
}

/** Montée à l’ouverture : une saisie abandonnée ne reste pas pour la fois suivante. */
export function RetraitMedia({ media, refus, fermer }: { media: MediaImporte; refus: string | null; fermer: () => void }) {
  const [saisie, setSaisie] = useState("");
  const { title: nom, size_bytes: place } = media;
  if (refus !== null)
    return <Confirmation ouvert fermer={fermer} danger bloque titre={`${nom} ne peut pas être retiré`} texte={refus} action="Retirer" surAction={async () => {}} />;
  return (
    <Confirmation
      ouvert
      fermer={fermer}
      danger
      bloque={!retraitConfirme(saisie, nom)}
      titre={`Retirer ${nom} ?`}
      texte={consequencesRetrait(media)}
      action="Retirer"
      surAction={() => source.retirerMedia(media.key).then(() => {
        annoncer("Retrait demandé", nom);
        invalider();
      })}
    >
      {place !== null && <p className="chiffres mt-0 mb-4 text-base">Place libérée : <strong className="font-medium">{taille(place)}</strong></p>}
      <ChampConfirmation mot={nom} suite="pour confirmer le retrait" valeur={saisie} surSaisie={setSaisie} />
    </Confirmation>
  );
}

export const retraitConfirme = (saisie: string, nom: string): boolean => saisie.trim() === nom;

export function consequencesRetrait(media: MediaImporte): string {
  const fichiers = estProxmox(media.family) ? "Ses fichiers et son ISO sont effacés du serveur."
    : media.key.startsWith("winpe/") ? "Ses fichiers sont effacés du serveur, sauf l’image Windows qu’elle utilise, qui se retire à part."
      : "Ses fichiers sont effacés du serveur.";
  return `${fichiers} Les appareils déjà installés ne sont pas touchés. Les modèles qui l’utilisent restent, à compléter avec un autre média. Pour le retrouver, il faudra l’importer de nouveau.`;
}

const ETATS_PREPARATION = {
  pending: { libelle: "En attente" },
  running: { libelle: "Préparation" },
  failed: { libelle: "Échec", point: "bg-kumo-danger" },
};

function CartePreparation({ preparation: p }: { preparation: PreparationMedia }) {
  const moi = useMoi();
  return (
    <CarteSysteme
      logo={<LogoFamille id={p.title === "Média Red Hat" ? "rhel" : p.title === "Média SUSE Linux Enterprise Server" ? "sles" : "windows"} taille={26} />}
      titre={p.title}
      precision={p.source ?? "Fichier à préparer"}
      etat={<Etat {...ETATS_PREPARATION[p.state]} />}
      pied={(
        <>
          <span className="min-w-0 text-pretty">
            {p.message ?? "La préparation commencera sous peu."}
            {p.received_bytes !== null && <span className="chiffres"> · {taille(p.received_bytes)}{p.total_bytes !== null && ` sur ${taille(p.total_bytes)}`}</span>}
          </span>
          {(peut(moi, "logs.read") || (p.followable && peut(moi, "images.write"))) && <a href={lien(`/activite/serveur/${p.job}`)} className="shrink-0 text-kumo-link">Voir la tâche</a>}
        </>
      )}
    />
  );
}

/** Ce que l’image permet à un appareil, ou ce qu’il en attend. */
function FenetreUsages({ source: usages, nom, fermer }: { source: () => Promise<UsagesSysteme>; nom: string; fermer: () => void }) {
  const [lire] = useState(() => usages);
  const { donnees, erreur } = useLecture<UsagesSysteme>(lire);
  const groupes = [
    { titre: "Modèles d’installation", lignes: donnees?.models?.map((m) => ({ id: m.id, nom: m.name, vers: lien(`/systemes/modeles/${m.id}`), fin: "" })) ?? [] },
    { titre: "Appareils", lignes: donnees?.devices?.map((a) => ({ id: a.id, nom: a.label, vers: lien(`/appareils/${a.id}`), fin: a.reason })) ?? [] },
  ].filter((g) => g.lignes.length > 0);
  return (
    <LayerDialog.Root open onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Où est utilisé {nom} ?</LayerDialog.Title>
        <LayerDialog.Body>
          {erreur ? <p role="alert" className="m-0 text-base text-kumo-danger">{erreur.message}</p>
            : !donnees ? <Loader aria-label="Chargement" />
              : groupes.length === 0 ? <p className="m-0 text-base text-kumo-subtle">Aucun modèle ni appareil pour le moment.</p>
                : (
                  <div className="flex flex-col gap-5">
                    {groupes.map((g) => (
                      <section key={g.titre}>
                        <h3 className="m-0 mb-1 text-sm font-medium text-kumo-subtle">{g.titre}</h3>
                        <ul className="m-0 list-none p-0">
                          {g.lignes.map((l) => (
                            <li key={l.id} className="flex items-center justify-between gap-4 border-t border-kumo-hairline py-2.5 text-base first:border-t-0">
                              <a href={l.vers} onClick={fermer} className="text-kumo-link">{l.nom}</a>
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

const ETATS_SERVICE: Record<SystemeService["state"], { libelle: string; point?: string }> = {
  absent: { libelle: "À télécharger", point: "bg-kumo-warning" },
  ready: ETATS_IMAGE.ready,
  pending: ETATS_IMAGE.pending,
  failed: ETATS_IMAGE.failed,
  preparing: { libelle: "Préparation en cours" },
  deleting: ETATS_MEDIA.deleting,
};

function ServiceAlpine() {
  const moi = useMoi();
  const [actif, setActif] = useState(false);
  const [confirmation, setConfirmation] = useState<string | null>(null);
  const { donnees: service, erreur } = useLecture(source.systemeService, actif ? 4000 : undefined);
  if (service) {
    const occupe = service.state === "pending" || service.state === "preparing" || service.state === "deleting";
    if (occupe !== actif) setActif(occupe);
  }
  if (!service) return erreur ? <Bloc titre="Système de service"><p role="alert" className="m-0">{erreur.message}</p></Bloc> : null;

  const modifiable = peut(moi, "images.write");
  const retirer = async () => {
    try {
      await source.retirerService(confirmation?.trim() ?? "");
      annoncer("Retrait d’Alpine demandé");
    } finally {
      invalider();
    }
  };
  return (
    <Bloc titre="Système de service" fin={<Etat {...ETATS_SERVICE[service.state]} />}>
      Alpine Linux {service.version} sert à inventorier et à dépanner les appareils démarrés par le réseau.
      {erreur && <p role="alert" className="mt-2 mb-0">{erreur.message}</p>}
      {service.message && <p className="mt-2 mb-0">{service.message}</p>}
      {service.progress !== null && <Meter className="mt-2" label="Préparation d’Alpine" value={service.progress} customValue={`${service.progress} %`} />}
      {modifiable && service.actions.download?.allowed && (
        <div className="mt-3">
          <Button size="sm" variant="secondary" onClick={() => void executer(source.preparerService(), "Préparation demandée")}>
            {service.state === "failed" && service.operation === "prepare" ? "Relancer la préparation" : "Préparer maintenant"}
          </Button>
        </div>
      )}
      {modifiable && service.actions.delete?.allowed && (
        <div className="mt-3"><Button size="sm" variant="secondary" onClick={() => setConfirmation("")}>Retirer Alpine…</Button></div>
      )}
      {modifiable && service.stored && service.state !== "deleting" && service.actions.delete?.reason && (
        <p className="mt-2 mb-0 text-sm">{service.actions.delete.reason}</p>
      )}
      {service.job && peut(moi, "logs.read") && <a href={lien(`/activite/serveur/${service.job}`)} className="mt-3 block text-sm text-kumo-link">Voir la tâche</a>}
      {modifiable && confirmation !== null && (
        <Confirmation ouvert fermer={() => setConfirmation(null)} titre="Retirer Alpine ?"
          texte="Le retrait supprime les versions d’Alpine présentes sur le serveur. Une nouvelle préparation sera nécessaire avant de réactiver le réseau PXE."
          action="Retirer Alpine" danger bloque={!retraitConfirme(confirmation, service.name) || !service.actions.delete?.allowed} surAction={retirer}>
          <ChampConfirmation mot={service.name} valeur={confirmation} surSaisie={setConfirmation} />
        </Confirmation>
      )}
    </Bloc>
  );
}

function Entretien() {
  const moi = useMoi();
  const { donnees: catalogue } = useLecture(source.catalogue);
  const modifiable = peut(moi, "images.write");
  const [stockage, setStockage] = useState(false);
  const regler = (auto: Catalogue["auto"]) => executer(source.automatiserCatalogue(auto), "Actualisation du catalogue enregistrée");
  return (
    <aside aria-label="Entretien des systèmes" className="flex shrink-0 flex-col gap-3.5 border-kumo-hairline px-4 pb-8 max-xl:border-t max-xl:pt-6 md:px-8 xl:w-[360px] xl:border-l xl:px-6 xl:pt-8">
      {catalogue && (
        <Bloc titre="Actualisation du catalogue" fin={<Switch aria-label="Actualiser automatiquement le catalogue" size="sm" disabled={!modifiable} checked={catalogue.auto.enabled} onCheckedChange={(enabled) => void regler({ ...catalogue.auto, enabled })} />}>
          TWT Deploy peut chercher seul les nouvelles versions. Une image Debian déjà présente, modifiée par son éditeur, est alors retéléchargée.
          <div className="mt-3 flex items-center justify-between gap-3">
            <Select aria-label="Fréquence" size="sm" disabled={!modifiable || !catalogue.auto.enabled} value={String(catalogue.auto.interval_hours)} onValueChange={(v) => void regler({ ...catalogue.auto, interval_hours: Number(v) })} items={{ "24": "Chaque jour", "168": "Chaque semaine", "720": "Tous les 30 jours" }} />
            {modifiable && <Button size="sm" variant="secondary" onClick={() => void executer(source.actualiserCatalogue(), "Recherche des nouvelles versions demandée")}>Chercher maintenant</Button>}
          </div>
        </Bloc>
      )}
      {moi?.admin && (
        <Bloc titre="Dossier d’import">
          Vous avez déjà un fichier ISO ? Déposez-le dans le dossier d’import du serveur, puis ajoutez-le depuis le catalogue.
          <div className="mt-3"><Button size="sm" variant="secondary" onClick={() => setStockage(true)}>Choisir le dossier</Button></div>
        </Bloc>
      )}
      {stockage && <FenetreStockage fermer={() => setStockage(false)} />}
      <ServiceAlpine />
    </aside>
  );
}
