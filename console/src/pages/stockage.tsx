/** Le dossier d’import des ISO : ce qui est retenu, le parcours du serveur et la demande d’un sous-dossier. */
import { source } from "@donnees";
import { Banner, Button, Input, LayerDialog, Loader } from "@cloudflare/kumo";
import { FolderIcon, FolderPlusIcon } from "@phosphor-icons/react";
import { useMemo, useState, type FormEvent } from "react";
import { SessionTerminee } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { DossierDemande, Dossiers, Stockage } from "../api/types.ts";
import { Details } from "../composants.tsx";
import { messageDEchec } from "../envoi.ts";
import { annoncer } from "../messages.ts";

export function FenetreStockage({ fermer }: { fermer: () => void }) {
  const { donnees, erreur } = useLecture(source.stockage);
  // `null` : rien n’a été saisi, le champ montre le dossier retenu.
  const [saisie, setSaisie] = useState<string | null>(null);
  const [parcours, setParcours] = useState(false);
  const [etat, setEtat] = useState<{ envoi: boolean; refus?: string }>({ envoi: false });
  const valeur = saisie ?? donnees?.directory ?? "";

  const enregistrer = () => {
    setEtat({ envoi: true });
    source.choisirStockage(valeur).then(
      () => {
        annoncer("Dossier d’import enregistré");
        invalider();
        fermer();
      },
      (echec: Error) => {
        if (!(echec instanceof SessionTerminee)) setEtat({ envoi: false, refus: messageDEchec(echec) });
      },
    );
  };

  return (
    <LayerDialog.Root open onOpenChange={(o) => !o && !etat.envoi && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>{parcours ? "Choisir un dossier" : "Stockage des ISO"}</LayerDialog.Title>
        <LayerDialog.Description>
          {parcours ? "Les dossiers du serveur, et non ceux de cet ordinateur." : "Le serveur y reçoit les nouveaux médias. Ceux déjà préparés restent à leur place."}
        </LayerDialog.Description>
        <LayerDialog.Body>
          {erreur && <p role="alert" className="m-0 text-base text-kumo-danger">{erreur.message}</p>}
          {!donnees ? !erreur && <Loader aria-label="Chargement" />
            : parcours ? (
              <Parcours depart={valeur.trim()} retour={() => setParcours(false)} choisir={(chemin) => { setSaisie(chemin); setEtat({ envoi: false }); setParcours(false); }} />
            ) : (
              <div className="flex flex-col gap-4">
                <VueEmplacements stockage={donnees} />
                <Input
                  label="Dossier d’import des ISO" className="font-mono" value={valeur} placeholder={donnees.default_inbox} maxLength={1024}
                  onChange={(e) => setSaisie(e.target.value)} spellCheck={false} autoComplete="off" autoCapitalize="none"
                  description={`Vide : le dossier par défaut, ${donnees.default_inbox}.`}
                />
                <div><Button variant="secondary" icon={FolderIcon} onClick={() => setParcours(true)}>Parcourir</Button></div>
                {etat.refus && <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{etat.refus}</p>}
              </div>
            )}
        </LayerDialog.Body>
        {!parcours && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action disabled={!donnees || etat.envoi} onClick={enregistrer}>Enregistrer le répertoire</LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}

export function VueEmplacements({ stockage }: { stockage: Stockage }) {
  const chemin = (valeur: string) => <span className="font-mono text-sm break-all">{valeur}</span>;
  return (
    <Details
      lignes={[
        { libelle: "Fichiers de démarrage PXE", valeur: chemin(stockage.http_root) },
        { libelle: "Import de fichiers locaux", valeur: chemin(stockage.inbox) },
        ...(stockage.isos === null ? [] : [
          { libelle: "Téléchargements temporaires des ISO", valeur: chemin(stockage.directory) },
          { libelle: "ISO conservées pour Ubuntu et Proxmox", valeur: chemin(stockage.isos) },
        ]),
      ]}
    />
  );
}

/** Le service de traitement crée le dossier : la demande est suivie jusqu’à sa réponse. */
function Parcours({ depart, choisir, retour }: { depart: string; choisir: (chemin: string) => void; retour: () => void }) {
  const [lieu, setLieu] = useState({ chemin: depart, essai: 0 });
  const [demande, setDemande] = useState<DossierDemande | null>(null);
  const [avis, setAvis] = useState("");
  const [envoi, setEnvoi] = useState(false);
  const lireTache = useMemo(() => demande && (() => source.tache(demande.job)), [demande]);
  const { donnees: tache, erreur: suiviPerdu } = useLecture(lireTache, 1000);
  const ouvrir = (chemin: string) => {
    setAvis("");
    setLieu((avant) => ({ chemin, essai: avant.essai + 1 }));
  };

  if (demande && tache?.id === demande.job && tache.status !== "pending" && tache.status !== "running") {
    setDemande(null);
    if (tache.status === "success") {
      ouvrir(demande.path);
      setAvis("Dossier créé. Vous pouvez maintenant le choisir.");
    } else setAvis(tache.message ?? "Impossible de créer le dossier.");
  }

  const creer = (parent: string, nom: string) => {
    setEnvoi(true);
    setAvis("");
    source.creerDossier(parent, nom).then(
      (creation) => {
        setEnvoi(false);
        setDemande(creation);
      },
      (echec: Error) => {
        setEnvoi(false);
        if (!(echec instanceof SessionTerminee)) setAvis(messageDEchec(echec));
      },
    );
  };

  return (
    <div className="flex flex-col gap-3">
      <Liste key={`${lieu.essai}:${lieu.chemin}`} chemin={lieu.chemin} occupe={envoi || demande !== null} ouvrir={ouvrir} actualiser={() => ouvrir(lieu.chemin)} creer={creer} choisir={choisir} retour={retour} />
      {demande && <p role="status" className="m-0 flex items-center gap-2 text-sm text-kumo-subtle"><Loader size={13} aria-hidden="true" />{suiviPerdu ? "Le suivi est indisponible. La création reste demandée." : "Création du dossier…"}</p>}
      {avis && <Banner size="sm" title={avis} />}
    </div>
  );
}

interface PropsParcours {
  occupe: boolean;
  ouvrir: (chemin: string) => void;
  actualiser: () => void;
  creer: (parent: string, nom: string) => void;
  choisir: (chemin: string) => void;
  retour: () => void;
}

function Liste({ chemin, ...props }: PropsParcours & { chemin: string }) {
  const [lire] = useState(() => () => source.dossiers(chemin));
  const { donnees, erreur } = useLecture(lire);
  if (donnees) return <VueParcours dossiers={donnees} {...props} />;
  if (!erreur) return <Loader aria-label="Chargement des dossiers" />;
  return (
    <div className="flex flex-col gap-3">
      <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{erreur.message}</p>
      <div className="flex flex-wrap gap-2">
        <Button variant="secondary" onClick={() => props.ouvrir("")}>Revenir aux emplacements de stockage</Button>
        <Button variant="secondary" onClick={props.actualiser}>Réessayer</Button>
        <Button variant="ghost" onClick={props.retour}>Retour</Button>
      </div>
    </div>
  );
}

function Rang({ nom, detail, bloque, surClic }: { nom: string; detail: string | null; bloque: boolean; surClic: () => void }) {
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <button type="button" disabled={bloque} onClick={surClic} className="flex w-full cursor-pointer items-center gap-3 rounded-md px-2 py-2 text-left text-base hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none disabled:cursor-default disabled:text-kumo-subtle disabled:hover:bg-transparent">
        <FolderIcon size={18} className="shrink-0 text-kumo-subtle" />
        <span className="min-w-0">
          <span className="block break-all">{nom}</span>
          {detail && <span className="block text-sm text-pretty text-kumo-subtle">{detail}</span>}
        </span>
      </button>
    </li>
  );
}

export function VueParcours({ dossiers, occupe, ouvrir, actualiser, creer, choisir, retour }: PropsParcours & { dossiers: Dossiers }) {
  const [nom, setNom] = useState<string | null>(null);
  const { path, parent, directories } = dossiers;
  const messages = [
    dossiers.selection_reason && (dossiers.can_create ? "Choisissez un sous-dossier ou créez-en un ici." : dossiers.selection_reason),
    directories.length === 0 && (path === null ? "Aucun espace de stockage à afficher." : "Aucun sous-dossier à afficher."),
    dossiers.truncated && "La liste est limitée à 256 dossiers. Vous pouvez aussi saisir le chemin.",
  ].filter(Boolean);
  const demander = (e: FormEvent) => {
    e.preventDefault();
    if (path !== null && nom?.trim()) creer(path, nom.trim());
  };
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-3">
        <p className="m-0 min-w-0 font-mono text-sm break-all">{path ?? "Emplacements de stockage"}</p>
        <div className="flex shrink-0 gap-2">
          {dossiers.can_create && <Button size="sm" variant="secondary" icon={FolderPlusIcon} disabled={occupe} onClick={() => setNom("")}>Nouveau dossier</Button>}
          <Button size="sm" variant="ghost" onClick={actualiser}>Actualiser</Button>
        </div>
      </div>
      {nom !== null && path !== null && (
        <form onSubmit={demander} className="flex items-end gap-2">
          <Input label="Nom du dossier" className="font-mono" value={nom} maxLength={128} onChange={(e) => setNom(e.target.value)} autoFocus autoComplete="off" autoCapitalize="none" spellCheck={false} />
          <Button type="submit" variant="secondary" disabled={occupe || !nom.trim()}>Créer le dossier</Button>
        </form>
      )}
      <ul aria-label="Dossiers" className="m-0 max-h-72 list-none overflow-y-auto rounded-lg p-1 ring ring-kumo-hairline">
        {path !== null && <Rang nom=".." detail={parent === null ? "Revenir aux emplacements de stockage" : "Dossier parent"} bloque={false} surClic={() => ouvrir(parent ?? "")} />}
        {directories.map((d) => <Rang key={d.path} nom={d.name} detail={d.unavailable ?? d.note} bloque={d.unavailable !== null} surClic={() => ouvrir(d.path)} />)}
      </ul>
      {messages.length > 0 && <p role="status" className="m-0 text-sm text-pretty text-kumo-subtle">{messages.join(" ")}</p>}
      <div className="flex flex-wrap justify-end gap-2">
        <Button variant="secondary" onClick={retour}>Retour</Button>
        <Button variant="primary" disabled={!dossiers.selectable || path === null} onClick={() => path !== null && choisir(path)}>Choisir ce dossier</Button>
      </div>
    </div>
  );
}
