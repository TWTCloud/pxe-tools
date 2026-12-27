/** La liste des modèles d’installation, et les commandes qui portent sur l’ensemble. */
import { source } from "@donnees";
import { Badge, Banner, Button, DropdownMenu, Input, LayerCard, LayerDialog, Loader } from "@cloudflare/kumo";
import { ArrowsClockwiseIcon, CopyIcon, DotsThreeIcon, DownloadSimpleIcon, FileArrowUpIcon, PencilSimpleIcon, PlusIcon, TrashIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { Modele } from "../api/types.ts";
import { Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { Creer, Exporter, Importer } from "../modeles/fenetres.tsx";
import { familleModele, nomFamille } from "../modeles/saisie.ts";
import { aller, lien, useRoute } from "../route.ts";

export const TYPES_MODELE: Record<Modele["method"], string> = {
  winpe: "Windows",
  automatic: "Automatique",
  debian_guided: "Debian simple",
  debian_advanced: "Debian sur mesure",
  legacy: "Ancien format",
};

export function Modeles() {
  const moi = useMoi();
  const modifiable = peut(moi, "presets.write");
  const { donnees, erreur } = useLecture(source.modeles);
  // « Créer un modèle Windows », depuis la liste des systèmes : la fenêtre s’ouvre sur le bon système.
  const demande = useRoute().parametres.get("creer") === "windows" ? "windows" : undefined;
  const [fenetre, setFenetre] = useState<"creer" | "importer" | null>(demande ? "creer" : null);
  const ouverte = modifiable ? fenetre : null;
  const fermer = () => {
    setFenetre(null);
    if (demande) aller("/systemes/modeles");
  };
  return (
    <Page>
      <EnTete
        titre="Modèles d’installation"
        texte="Des réglages préparés une fois pour toutes : compte, mot de passe, disques, logiciels. Il en faut un pour installer Debian ou Windows ; les autres systèmes peuvent s’en passer."
        actions={modifiable && (
          <>
            {donnees?.git && <Button variant="ghost" icon={ArrowsClockwiseIcon} onClick={() => void executer(source.synchroniserModeles(), "Synchronisation Git demandée", "Son résultat apparaît dans Activité.")}>Synchroniser</Button>}
            <Button variant="secondary" icon={FileArrowUpIcon} onClick={() => setFenetre("importer")}>Importer</Button>
            <Button variant="primary" icon={PlusIcon} onClick={() => setFenetre("creer")}>Créer un modèle</Button>
          </>
        )}
      />
      {erreur && <Banner className="mb-4" variant="error" title="La liste n’a pas pu être lue" description={erreur.message} />}
      {!donnees ? !erreur && <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div> : <ListeModeles modeles={donnees.presets} />}
      <LayerDialog.Root open={ouverte !== null} onOpenChange={(o) => !o && fermer()}>
        {ouverte === "creer" && <Creer fermer={fermer} systeme={demande} />}
        {ouverte === "importer" && <Importer modeles={donnees?.presets ?? []} fermer={fermer} />}
      </LayerDialog.Root>
    </Page>
  );
}

export function ListeModeles({ modeles }: { modeles: Modele[] }) {
  if (modeles.length === 0)
    return (
      <div className="rounded-xl px-6 py-14 text-center text-base text-kumo-subtle ring ring-kumo-hairline">
        Aucun modèle. Il en faut un pour installer Debian ou Windows.
      </div>
    );
  return (
    <LayerCard>
      <LayerCard.Primary className="gap-0 overflow-hidden p-0">
        <ul className="m-0 list-none p-0">
          {modeles.map((m) => <LigneModele key={m.id} modele={m} />)}
        </ul>
      </LayerCard.Primary>
    </LayerCard>
  );
}

function LigneModele({ modele }: { modele: Modele }) {
  const [fenetre, setFenetre] = useState<"dupliquer" | "exporter" | "supprimer" | null>(null);
  const [nom, setNom] = useState("");
  const { name, actions } = modele;
  const retenu = actions !== null && !actions.delete.allowed;
  return (
    <li className="flex items-start gap-4 border-t border-kumo-hairline py-3.5 pr-3 pl-4 first:border-t-0">
      <LogoFamille id={familleModele(modele.family)} taille={20} />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <h2 className="m-0 text-base font-medium">{actions ? <a href={lien(`/systemes/modeles/${modele.id}`)} className="text-kumo-default no-underline hover:underline">{name}</a> : name}</h2>
          {modele.git_conflict && <Badge variant="warning" appearance="dot" className="rounded-lg whitespace-nowrap">Conflit Git</Badge>}
        </div>
        {modele.description && <p className="m-0 text-sm text-pretty text-kumo-subtle">{modele.description}</p>}
        <p className="m-0 mt-0.5 text-sm text-kumo-subtle">
          {[nomFamille(modele.family), modele.version, TYPES_MODELE[modele.method], modele.devices > 0 && (modele.devices > 1 ? `${modele.devices} appareils` : "1 appareil")].filter(Boolean).join(" · ")}
        </p>
      </div>
      {actions && (
        <DropdownMenu>
          <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${name}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
          <DropdownMenu.Content className="min-w-52">
            <DropdownMenu.Item icon={PencilSimpleIcon} onClick={() => aller(`/systemes/modeles/${modele.id}`)}>Modifier</DropdownMenu.Item>
            <DropdownMenu.Item icon={DownloadSimpleIcon} onClick={() => setFenetre("exporter")}>Exporter…</DropdownMenu.Item>
            {actions.duplicate && (
              <DropdownMenu.Item icon={CopyIcon} onClick={() => { setNom(`${name} (copie)`); setFenetre("dupliquer"); }}>Dupliquer…</DropdownMenu.Item>
            )}
            <DropdownMenu.Separator />
            <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => setFenetre("supprimer")}>Supprimer…</DropdownMenu.Item>
          </DropdownMenu.Content>
        </DropdownMenu>
      )}
      <LayerDialog.Root open={fenetre === "exporter"} onOpenChange={(o) => !o && setFenetre(null)}>
        {fenetre === "exporter" && <Exporter id={modele.id} nom={name} />}
      </LayerDialog.Root>
      <Confirmation
        ouvert={fenetre === "dupliquer"}
        fermer={() => setFenetre(null)}
        titre={`Dupliquer « ${name} »`}
        texte="La copie reprend tous les réglages, compte et mot de passe compris."
        action="Dupliquer"
        bloque={!nom.trim()}
        surAction={() => source.dupliquerModele(modele.id, nom.trim()).then(() => {
          annoncer("Modèle dupliqué", nom.trim());
          invalider();
        })}
      >
        <Input label="Nom de la copie" maxLength={100} value={nom} onChange={(e) => setNom(e.target.value)} />
      </Confirmation>
      <Confirmation
        ouvert={fenetre === "supprimer"}
        fermer={() => setFenetre(null)}
        danger
        bloque={retenu}
        titre={retenu ? `« ${name} » ne peut pas être supprimé` : `Supprimer le modèle « ${name} » ?`}
        texte={retenu
          ? "Des appareils dépendent encore de ce modèle d’ancien format. Installez-les avec un autre modèle, puis revenez le supprimer."
          : "Les appareils déjà installés ou réglés avec lui ne changent pas. Il disparaît aussi du dépôt Git, si un dépôt est réglé."}
        action="Supprimer"
        surAction={() => source.supprimerModele(modele.id).then(() => {
          annoncer("Modèle supprimé", name);
          invalider();
        })}
      />
    </li>
  );
}
