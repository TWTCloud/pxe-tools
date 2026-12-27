/** Jetons d’accès à l’API : les siens sur « Mon compte », ceux de tous les comptes depuis les réglages. */
import { source } from "@donnees";
import { Badge, Button, ClipboardText, DropdownMenu, Input, LayerDialog, Select } from "@cloudflare/kumo";
import { ArrowsClockwiseIcon, DotsThreeIcon, PlusIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useCallback, useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { CompteUtilisateur, DroitConnu, Jeton, Jetons as VueJetons, SaisieJeton } from "../api/types.ts";
import { Confirmation } from "../composants.tsx";
import { annoncer } from "../messages.ts";
import { enErreur } from "../modeles/champs.tsx";
import { Echec, useEnvoi } from "../modeles/fenetres.tsx";
import { Attente } from "../reglages/communs.tsx";
import { quandExact } from "../temps.ts";
import { ChoixDroits, libelles } from "./droits.tsx";

const DUREES: Record<SaisieJeton["validity"], string> = {
  "24h": "24 heures", "7d": "7 jours", "30d": "30 jours (conseillé)", "90d": "90 jours", custom: "Jusqu’à une date précise", never: "Sans expiration",
};

export function echeance(jeton: Jeton): string {
  if (jeton.state === "revoked") return jeton.revoked_at ? `Révoqué : ${quandExact(jeton.revoked_at)}.` : "Révoqué.";
  if (!jeton.expires_at) return "Sans expiration.";
  return `${jeton.state === "expired" ? "Expiré" : "Expire"} : ${quandExact(jeton.expires_at)}.`;
}

/** La saisie est à l’heure du navigateur ; le serveur attend le temps universel. */
export const enTempsUniversel = (saisie: string): string =>
  Number.isNaN(Date.parse(saisie)) ? "" : new Date(saisie).toISOString().slice(0, 16);

/** `tous` : la vue d’un administrateur, qui révoque les jetons des autres sans pouvoir les lire ni les renouveler. */
export function Jetons({ tous = false }: { tous?: boolean }) {
  const { donnees, erreur } = useLecture(useCallback(() => source.jetons(tous), [tous]));
  // Le secret ne vit que dans cet état : ni dans les données relues, ni dans le navigateur.
  const [secret, setSecret] = useState<string>();
  const [creation, setCreation] = useState(false);
  const [renouvellement, setRenouvellement] = useState<Jeton>();
  const [retrait, setRetrait] = useState<Jeton>();
  if (!donnees) return <Attente erreur={erreur} />;
  return (
    <>
      {!tous && (
        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
          <p className="m-0 min-w-0 flex-1 basis-72 text-base text-pretty text-kumo-subtle">Un jeton permet à un programme d’utiliser PXE Tools à votre place, sans connaître votre mot de passe.</p>
          <Button size="sm" variant="secondary" icon={PlusIcon} disabled={donnees.offered.length === 0} onClick={() => setCreation(true)}>Créer un jeton</Button>
        </div>
      )}
      <ListeJetons jetons={donnees.tokens} droits={donnees.rights} tous={tous} renouveler={setRenouvellement} revoquer={setRetrait} />
      <LayerDialog.Root open={creation} onOpenChange={(ouvert) => !ouvert && setCreation(false)}>
        {creation && <CreerJeton vue={donnees} surSecret={(s) => { setCreation(false); setSecret(s); }} />}
      </LayerDialog.Root>
      <FenetreSecret secret={secret} fermer={() => setSecret(undefined)} />
      <Confirmation ouvert={renouvellement !== undefined} fermer={() => setRenouvellement(undefined)} titre={`Renouveler « ${renouvellement?.name ?? ""} » ?`} action="Renouveler"
        texte="Un nouveau secret remplace l’ancien, qui cesse aussitôt de fonctionner. Ses droits et sa date d’expiration ne changent pas."
        surAction={() => source.renouvelerJeton(renouvellement!.id, renouvellement!.rights).then(({ secret }) => { setSecret(secret); invalider(); })} />
      <Confirmation ouvert={retrait !== undefined} fermer={() => setRetrait(undefined)} danger titre={`Révoquer « ${retrait?.name ?? ""} » ?`} action="Révoquer"
        texte="Le programme qui utilise ce jeton perdra aussitôt l’accès à PXE Tools."
        surAction={() => source.revoquerJeton(retrait!.id).then(() => { annoncer("Jeton révoqué", retrait!.name); invalider(); })} />
    </>
  );
}

/** Un compte de service ne se connecte pas : un administrateur lui crée ses jetons. */
export function JetonDeService({ compte, droits, fermer }: { compte: CompteUtilisateur | undefined; droits: DroitConnu[]; fermer: () => void }) {
  const [secret, setSecret] = useState<string>();
  return (
    <>
      <LayerDialog.Root open={compte !== undefined} onOpenChange={(ouvert) => !ouvert && fermer()}>
        {compte && <CreerJeton vue={{ rights: droits, offered: compte.rights }} service={compte} surSecret={(s) => { fermer(); setSecret(s); }} />}
      </LayerDialog.Root>
      <FenetreSecret secret={secret} fermer={() => setSecret(undefined)} />
    </>
  );
}

/** Une fenêtre d’alerte ne se ferme pas d’un clic à côté : le secret ne se relit pas. */
function FenetreSecret({ secret, fermer }: { secret: string | undefined; fermer: () => void }) {
  return (
    <LayerDialog.Alert open={secret !== undefined} onOpenChange={(ouvert) => !ouvert && fermer()}>
      <LayerDialog.Content>
        <LayerDialog.Title>Copiez votre jeton maintenant</LayerDialog.Title>
        <LayerDialog.Body>
          <SecretAffiche secret={secret ?? ""} />
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Fermer">
          <LayerDialog.Action onClick={fermer}>J’ai copié le jeton</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Alert>
  );
}

export function SecretAffiche({ secret }: { secret: string }) {
  return (
    <div className="flex flex-col gap-3">
      <p className="m-0 text-base text-pretty text-kumo-default">Il ne sera plus jamais affiché. Rangez-le dans un endroit sûr.</p>
      <ClipboardText text={secret} labels={{ copyAction: "Copier le jeton" }} tooltip={{ text: "Copier", copiedText: "Copié" }} />
    </div>
  );
}

export function ListeJetons({ jetons, droits, tous, renouveler, revoquer }: {
  jetons: Jeton[]; droits: DroitConnu[]; tous: boolean; renouveler: (jeton: Jeton) => void; revoquer: (jeton: Jeton) => void;
}) {
  if (jetons.length === 0) return <p className="m-0 border-t border-kumo-hairline px-4 py-6 text-base text-kumo-subtle">Aucun jeton.</p>;
  return (
    <>
      {jetons.map((jeton) => (
        <div key={jeton.id} className="flex items-center justify-between gap-3 border-t border-kumo-hairline px-4 py-3">
          <div className="min-w-0">
            <div className="text-base font-medium text-kumo-default">{jeton.name}{tous && <span className="font-normal text-kumo-subtle"> · {jeton.owner}</span>}{tous && jeton.service && <Badge variant="outline" className="ml-2">Service</Badge>}</div>
            <div className="text-sm text-pretty text-kumo-subtle">{echeance(jeton)}</div>
            <div className="text-sm text-pretty text-kumo-subtle">{libelles(droits, jeton.rights)}</div>
          </div>
          {jeton.state !== "revoked" && (
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${jeton.name}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
              <DropdownMenu.Content className="min-w-48">
                {jeton.own && !tous && jeton.state === "active" && (
                  <>
                    <DropdownMenu.Item icon={ArrowsClockwiseIcon} onClick={() => renouveler(jeton)}>Renouveler…</DropdownMenu.Item>
                    <DropdownMenu.Separator />
                  </>
                )}
                <DropdownMenu.Item icon={ProhibitIcon} variant="danger" onClick={() => revoquer(jeton)}>Révoquer…</DropdownMenu.Item>
              </DropdownMenu.Content>
            </DropdownMenu>
          )}
        </div>
      ))}
    </>
  );
}

function CreerJeton({ vue, service, surSecret }: { vue: Pick<VueJetons, "rights" | "offered">; service?: CompteUtilisateur; surSecret: (secret: string) => void }) {
  const [nom, setNom] = useState("");
  const [duree, setDuree] = useState<SaisieJeton["validity"]>("30d");
  const [date, setDate] = useState("");
  const [droits, setDroits] = useState(vue.offered.slice(0, 1));
  const { envoi, refus, message, envoyer } = useEnvoi();
  const creer = () =>
    envoyer(async () => {
      const { secret } = await source.creerJeton({ name: nom.trim(), rights: droits, validity: duree, expires_at: duree === "custom" ? enTempsUniversel(date) : "", account: service?.id ?? "" });
      surSecret(secret);
      invalider();
    });
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{service ? `Créer un jeton pour « ${service.username} »` : "Créer un jeton"}</LayerDialog.Title>
      <LayerDialog.Description>
        {service
          ? "Pour remplacer un jeton sans coupure : créez le nouveau, mettez-le en place dans le programme, puis révoquez l’ancien dans « Jetons de tous les comptes »."
          : "Donnez-lui seulement les droits dont le programme a besoin."}
      </LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Input label="Nom du jeton" placeholder="Suivi du parc" maxLength={100} value={nom} onChange={(e) => setNom(e.target.value)} {...enErreur(refus.name)} />
          <Select label="Valable pendant" className="w-full" value={duree} onValueChange={(v) => setDuree(v as SaisieJeton["validity"])} items={DUREES} />
          {duree === "custom" && <Input type="datetime-local" label="Date et heure d’expiration" value={date} onChange={(e) => setDate(e.target.value)} {...enErreur(refus.expires_at)} />}
          <ChoixDroits droits={vue.rights.filter((d) => vue.offered.includes(d.key))} choisis={droits} changer={setDroits} />
          <Echec message={message} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={envoi || !nom.trim() || droits.length === 0 || (duree === "custom" && !date)} onClick={creer}>Créer le jeton</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}
