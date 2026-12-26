/** La liste des modèles d’installation : dupliquer et supprimer ici, créer et modifier dans la console actuelle. */
import { source } from "@donnees";
import { Badge, Banner, Button, DropdownMenu, Input, LayerCard, LinkButton, Loader } from "@cloudflare/kumo";
import { CopyIcon, DotsThreeIcon, FileArrowUpIcon, PencilSimpleIcon, PlusIcon, TrashIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { familleImage } from "../api/systemes-prets.ts";
import type { Modele } from "../api/types.ts";
import { Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { annoncer } from "../messages.ts";
import { famille } from "../systemes.ts";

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
  return (
    <Page>
      <EnTete
        titre="Modèles d’installation"
        texte="Des réglages préparés une fois pour toutes : compte, mot de passe, disques, logiciels. Il en faut un pour installer Debian ou Windows ; les autres systèmes peuvent s’en passer."
        actions={modifiable && (
          <>
            <LinkButton href="/presets/import" variant="secondary" icon={FileArrowUpIcon}>Importer</LinkButton>
            <LinkButton href="/presets/new" variant="primary" icon={PlusIcon}>Créer un modèle</LinkButton>
          </>
        )}
      />
      {erreur && <Banner className="mb-4" variant="error" title="La liste n’a pas pu être lue" description={erreur.message} />}
      {!donnees ? !erreur && <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div> : <ListeModeles modeles={donnees.presets} />}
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
  const [fenetre, setFenetre] = useState<"dupliquer" | "supprimer" | null>(null);
  const [nom, setNom] = useState("");
  const { name, actions } = modele;
  const id = familleImage(modele.family);
  const retenu = actions !== null && !actions.delete.allowed;
  return (
    <li className="flex items-start gap-4 border-t border-kumo-hairline py-3.5 pr-3 pl-4 first:border-t-0">
      <LogoFamille id={id} taille={20} />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <h2 className="m-0 text-base font-medium">{name}</h2>
          {modele.git_conflict && <Badge variant="warning" appearance="dot" className="rounded-lg whitespace-nowrap">Conflit Git</Badge>}
        </div>
        {modele.description && <p className="m-0 text-sm text-pretty text-kumo-subtle">{modele.description}</p>}
        <p className="m-0 mt-0.5 text-sm text-kumo-subtle">
          {[famille(id).nom, modele.version, TYPES_MODELE[modele.method], modele.devices > 0 && (modele.devices > 1 ? `${modele.devices} appareils` : "1 appareil")].filter(Boolean).join(" · ")}
        </p>
      </div>
      {actions && (
        <DropdownMenu>
          <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${name}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
          <DropdownMenu.Content className="min-w-52">
            <DropdownMenu.Item icon={PencilSimpleIcon} onClick={() => window.location.assign(`/presets/${encodeURIComponent(modele.id)}`)}>Modifier</DropdownMenu.Item>
            {actions.duplicate && (
              <DropdownMenu.Item icon={CopyIcon} onClick={() => { setNom(`${name} (copie)`); setFenetre("dupliquer"); }}>Dupliquer…</DropdownMenu.Item>
            )}
            <DropdownMenu.Separator />
            <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => setFenetre("supprimer")}>Supprimer…</DropdownMenu.Item>
          </DropdownMenu.Content>
        </DropdownMenu>
      )}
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
