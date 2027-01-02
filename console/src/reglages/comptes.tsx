/** Comptes et droits : les comptes, les droits des groupes du fournisseur, les jetons de tous et le journal des accès. */
import { source } from "@donnees";
import { Badge, Button, Checkbox, DropdownMenu, Input, LayerDialog, Select, SensitiveInput } from "@cloudflare/kumo";
import { CheckCircleIcon, DotsThreeIcon, KeyIcon, PencilSimpleIcon, PlusIcon, ProhibitIcon, TrashIcon, UserIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { ChangementCompte, Comptes as VueComptes, CompteUtilisateur, DroitsDeGroupe, JournalAcces } from "../api/types.ts";
import { ChoixDroits, libelles } from "../comptes/droits.tsx";
import { Jetons, JetonDeService } from "../comptes/jetons.tsx";
import { Confirmation } from "../composants.tsx";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { enErreur } from "../modeles/champs.tsx";
import { Echec, useEnvoi } from "../modeles/fenetres.tsx";
import { aller } from "../route.ts";
import { quandExact } from "../temps.ts";
import { Attente, Ligne, Section } from "./communs.tsx";

type Edition = CompteUtilisateur | "nouveau";
type EditionGroupe = DroitsDeGroupe | "nouveau";

export function Comptes() {
  const { donnees: vue, erreur } = useLecture(source.comptes);
  const [edition, setEdition] = useState<Edition>();
  const [groupe, setGroupe] = useState<EditionGroupe>();
  const [retrait, setRetrait] = useState<CompteUtilisateur>();
  const [fenetre, setFenetre] = useState<"jetons" | "journal">();
  const [service, setService] = useState<CompteUtilisateur>();
  return (
    <Section id="comptes" corps="p-0" commande={vue?.managed && <Button size="sm" variant="secondary" icon={PlusIcon} onClick={() => setEdition("nouveau")}>Ajouter un compte</Button>}>
      {!vue ? <Attente erreur={erreur} /> : !vue.managed ? <Activation /> : (
        <>
          <ListeComptes vue={vue} modifier={setEdition} creerJeton={setService} desactiver={setRetrait} reactiver={(c) => void executer(source.changerCompte(c.id, { enabled: true }), "Compte réactivé", c.username)} />
          {vue.group_providers.length > 0 && <Groupes vue={vue} modifier={setGroupe} />}
          <Ligne titre="Jetons de tous les comptes" texte="Les accès à l’API créés par chaque compte.">
            <Button size="sm" variant="secondary" onClick={() => setFenetre("jetons")}>Consulter</Button>
          </Ligne>
          <Ligne titre="Journal des accès" texte="Les changements de comptes, de droits et de jetons.">
            <Button size="sm" variant="secondary" onClick={() => setFenetre("journal")}>Consulter</Button>
          </Ligne>
          <LayerDialog.Root open={edition !== undefined} onOpenChange={(ouvert) => !ouvert && setEdition(undefined)}>
            {edition !== undefined && <FenetreCompte vue={vue} compte={edition === "nouveau" ? undefined : edition} fermer={() => setEdition(undefined)} />}
          </LayerDialog.Root>
          <LayerDialog.Root open={groupe !== undefined} onOpenChange={(ouvert) => !ouvert && setGroupe(undefined)}>
            {groupe !== undefined && <FenetreGroupe vue={vue} groupe={groupe === "nouveau" ? undefined : groupe} fermer={() => setGroupe(undefined)} />}
          </LayerDialog.Root>
          <LayerDialog.Root open={fenetre !== undefined} onOpenChange={(ouvert) => !ouvert && setFenetre(undefined)}>
            {fenetre !== undefined && (
              <LayerDialog.Content closeLabel="Fermer">
                <LayerDialog.Title>{fenetre === "jetons" ? "Jetons de tous les comptes" : "Journal des accès"}</LayerDialog.Title>
                <LayerDialog.Body>{fenetre === "jetons" ? <Jetons tous /> : <Journal />}</LayerDialog.Body>
              </LayerDialog.Content>
            )}
          </LayerDialog.Root>
          <JetonDeService compte={service} droits={vue.rights} fermer={() => setService(undefined)} />
          <Confirmation ouvert={retrait !== undefined} fermer={() => setRetrait(undefined)} danger titre={`Désactiver le compte « ${retrait?.username ?? ""} » ?`} action="Désactiver"
            texte={retrait?.service
              ? "Ses jetons sont révoqués : le programme qui s’en sert perd aussitôt l’accès. Ses actions passées restent dans l’activité. Si vous réactivez ce compte, il lui faudra un nouveau jeton."
              : "Cette personne ne pourra plus se connecter et ses jetons sont révoqués. Ses actions passées restent dans l’activité, et vous pourrez réactiver le compte."}
            surAction={() => source.changerCompte(retrait!.id, { enabled: false }).then(() => { annoncer("Compte désactivé", retrait!.username); invalider(); })} />
        </>
      )}
    </Section>
  );
}

function Activation() {
  return (
    <Ligne titre="Comptes Authentik" texte="L’activation associe les identités Authentik à des comptes explicites. Votre compte devient le premier administrateur ; ajoutez ensuite les identités à autoriser.">
      <Button size="sm" variant="secondary" onClick={() => void executer(source.activerComptes(), "Gestion des comptes activée")}>Activer la gestion des comptes</Button>
    </Ligne>
  );
}

export function resume(compte: CompteUtilisateur, vue: Pick<VueComptes, "rights" | "external">): string {
  const droits = compte.admin ? "Administrateur : tous les droits" : compte.rights.length ? libelles(vue.rights, compte.rights) : "Aucun droit";
  if (vue.external || compte.service) return droits;
  const moyens = [...(compte.password ? ["mot de passe"] : []), ...compte.identities.map((i) => i.label)];
  return [
    droits,
    `Connexion : ${moyens.length ? moyens.join(", ") : "aucun moyen"}`,
    compte.break_glass && "compte de secours",
    compte.by_groups && "droits par groupes",
  ].filter(Boolean).join(" · ");
}

export function ListeComptes({ vue, modifier, creerJeton, desactiver, reactiver }: {
  vue: VueComptes; modifier: (compte: CompteUtilisateur) => void; creerJeton: (compte: CompteUtilisateur) => void; desactiver: (compte: CompteUtilisateur) => void; reactiver: (compte: CompteUtilisateur) => void;
}) {
  return (
    <>
      {vue.accounts.map((compte) => (
        <Ligne key={compte.id} texte={resume(compte, vue)}
          titre={<span className="flex items-center gap-2">{compte.username}{compte.current && <Badge variant="outline">Vous</Badge>}{compte.service && <Badge variant="outline">Service</Badge>}{!compte.enabled && <Badge variant="outline">Désactivé</Badge>}</span>}>
          <DropdownMenu>
            <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${compte.username}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
            <DropdownMenu.Content className="min-w-52">
              <DropdownMenu.Item icon={PencilSimpleIcon} onClick={() => modifier(compte)}>Modifier…</DropdownMenu.Item>
              {compte.service && compte.enabled && <DropdownMenu.Item icon={KeyIcon} disabled={compte.rights.length === 0} onClick={() => creerJeton(compte)}>Créer un jeton…</DropdownMenu.Item>}
              {compte.current && <DropdownMenu.Item icon={UserIcon} onClick={() => aller("/compte")}>Gérer mon compte</DropdownMenu.Item>}
              {!compte.current && <DropdownMenu.Separator />}
              {!compte.current && (compte.enabled
                ? <DropdownMenu.Item icon={ProhibitIcon} variant="danger" onClick={() => desactiver(compte)}>Désactiver…</DropdownMenu.Item>
                : <DropdownMenu.Item icon={CheckCircleIcon} onClick={() => reactiver(compte)}>Réactiver</DropdownMenu.Item>)}
            </DropdownMenu.Content>
          </DropdownMenu>
        </Ligne>
      ))}
    </>
  );
}

export interface SaisieModification {
  admin: boolean;
  rights: string[];
  password: string;
  unlink: string[];
  code: string;
}

const memes = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));

/** Ce qui n’a pas changé n’est pas envoyé : le serveur garde alors sa valeur, jusque dans les droits. */
export function changement(compte: CompteUtilisateur, saisie: SaisieModification): ChangementCompte {
  return {
    ...(saisie.admin !== compte.admin ? { admin: saisie.admin } : {}),
    ...(!saisie.admin && !compte.by_groups && !memes(saisie.rights, compte.rights) ? { rights: saisie.rights } : {}),
    ...(saisie.password ? { password: saisie.password } : {}),
    ...(saisie.unlink.length ? { unlink: saisie.unlink } : {}),
    ...(saisie.code.trim() ? { code: saisie.code.trim() } : {}),
  };
}

function FenetreCompte({ vue, compte, fermer }: { vue: VueComptes; compte: CompteUtilisateur | undefined; fermer: () => void }) {
  const [nom, setNom] = useState("");
  const [service, setService] = useState(compte?.service ?? false);
  const [v, setV] = useState<SaisieModification>({ admin: compte?.admin ?? false, rights: compte?.rights ?? [], password: "", unlink: [], code: "" });
  const changer = (c: Partial<SaisieModification>) => setV((x) => ({ ...x, ...c }));
  const { envoi, refus, message, envoyer } = useEnvoi();
  const local = !vue.external && !service;
  // Un compte de service ne se connecte pas et ne reçoit que des droits ouverts à l’API.
  const droits = service ? vue.rights.filter((d) => d.api) : vue.rights;
  const enregistrer = () =>
    envoyer(async () => {
      if (compte) await source.changerCompte(compte.id, changement(compte, v));
      else if (service) await source.creerCompte({ username: nom.trim(), password: "", admin: false, rights: v.rights.filter((cle) => droits.some((d) => d.key === cle)), code: "", service });
      else await source.creerCompte({ username: nom.trim(), password: v.password, admin: v.admin, rights: v.rights, code: v.code.trim(), service });
      annoncer(compte ? "Compte modifié" : "Compte ajouté", compte?.username ?? nom.trim());
      invalider();
      fermer();
    });
  const incomplet = compte ? Object.keys(changement(compte, v)).length === 0 : !nom.trim() || (local && !vue.providers && !v.password);
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{compte ? `Modifier « ${compte.username} »` : "Ajouter un compte"}</LayerDialog.Title>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          {!compte && <Input label={service ? "Nom du service" : vue.external ? "Identifiant Authentik" : "Identifiant"} autoComplete="off" spellCheck={false} maxLength={service ? 64 : 256} value={nom} onChange={(e) => setNom(e.target.value)} {...enErreur(refus.username)} />}
          {!compte && (
            <div className="flex flex-col gap-1.5">
              <Checkbox label="Compte de service, pour un programme" checked={service} onCheckedChange={(coche) => setService(Boolean(coche))} />
              {service && <p className="m-0 text-sm text-pretty text-kumo-subtle">Il utilise seulement l’API et ne peut pas se connecter à la console. Ses jetons restent valables au départ de la personne qui les a créés.</p>}
            </div>
          )}
          {local && <SensitiveInput label={compte ? "Nouveau mot de passe (facultatif)" : vue.providers ? "Mot de passe initial (facultatif)" : "Mot de passe initial"} autoComplete="new-password" value={v.password} onValueChange={(password) => changer({ password })}
            {...(refus.password ? enErreur(refus.password) : { description: compte || !vue.providers ? "12 caractères au minimum." : "12 caractères au minimum. Laissez vide pour un compte qui se connecte seulement par un fournisseur d’identité." })} />}
          {local && compte && compte.identities.length > 0 && (
            <div className="flex flex-col gap-2">
              {compte.identities.map((identite) => (
                <Checkbox key={identite.id} label={`Délier ${identite.label}`} checked={v.unlink.includes(identite.id)}
                  onCheckedChange={(coche) => changer({ unlink: coche ? [...v.unlink, identite.id] : v.unlink.filter((i) => i !== identite.id) })} />
              ))}
              {refus.unlink && <p role="alert" className="m-0 text-base text-kumo-danger">{refus.unlink}</p>}
            </div>
          )}
          {local && vue.providers && <Input label="Code de liaison (facultatif)" autoComplete="off" spellCheck={false} maxLength={20} value={v.code} onChange={(e) => changer({ code: e.target.value })}
            {...(refus.code ? enErreur(refus.code) : { description: "Code affiché à la personne quand son fournisseur d’identité l’a authentifiée sans compte TWT Deploy." })} />}
          {compte?.by_groups ? <DroitsParGroupes compte={compte} vue={vue} /> : (
            <>
              {!service && <Checkbox label="Administrateur : tous les droits" checked={v.admin} onCheckedChange={(coche) => changer({ admin: Boolean(coche) })} />}
              {(service || !v.admin) && <ChoixDroits droits={droits} choisis={v.rights} changer={(rights) => changer({ rights })} />}
            </>
          )}
          <Echec message={message} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={envoi || incomplet} onClick={enregistrer}>{compte ? "Enregistrer" : "Ajouter le compte"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

export function DroitsParGroupes({ compte, vue }: { compte: CompteUtilisateur; vue: Pick<VueComptes, "rights" | "external"> }) {
  return (
    <div className="flex flex-col gap-1.5">
      <p className="m-0 text-base text-pretty text-kumo-default">Les droits de ce compte viennent de ses groupes, recalculés à chaque connexion par le fournisseur : modifiez-les dans « Groupes des fournisseurs ».</p>
      <p className="m-0 text-base font-medium text-kumo-default">{compte.admin ? "Administrateur : tous les droits" : libelles(vue.rights, compte.rights) || "Aucun droit"}</p>
      {compte.identities.filter((i) => i.groups !== null).map((i) => (
        <p key={i.id} className="m-0 text-sm text-pretty text-kumo-subtle">Groupes reçus de {i.label} : {i.groups!.join(", ") || "aucun"}.</p>
      ))}
    </div>
  );
}

function Groupes({ vue, modifier }: { vue: VueComptes; modifier: (groupe: EditionGroupe) => void }) {
  return (
    <>
      <Ligne titre="Groupes des fournisseurs" texte="Les membres d’un groupe reçoivent ses droits à leur connexion par le fournisseur. Les comptes de secours ne sont jamais concernés.">
        <Button size="sm" variant="secondary" icon={PlusIcon} onClick={() => modifier("nouveau")}>Ajouter un groupe</Button>
      </Ligne>
      {vue.groups.map((g) => (
        <Ligne key={g.id} titre={<span>{g.name} <span className="font-normal text-kumo-subtle">· {g.provider}</span></span>} texte={g.admin ? "Administrateur : tous les droits" : libelles(vue.rights, g.rights) || "Aucun droit"}>
          <span className="flex gap-2">
            <Button size="sm" variant="ghost" shape="square" icon={KeyIcon} aria-label={`Modifier les droits du groupe ${g.name}`} onClick={() => modifier(g)} />
            <Button size="sm" variant="ghost" shape="square" icon={TrashIcon} aria-label={`Retirer les droits du groupe ${g.name}`} onClick={() => void executer(source.retirerGroupe(g.id), "Droits du groupe retirés", g.name)} />
          </span>
        </Ligne>
      ))}
    </>
  );
}

function FenetreGroupe({ vue, groupe, fermer }: { vue: VueComptes; groupe: DroitsDeGroupe | undefined; fermer: () => void }) {
  const [fournisseur, setFournisseur] = useState(vue.group_providers[0]?.name ?? "");
  const [nom, setNom] = useState("");
  const [admin, setAdmin] = useState(groupe?.admin ?? false);
  const [rights, setRights] = useState(groupe?.rights ?? []);
  const { envoi, refus, message, envoyer } = useEnvoi();
  const enregistrer = () =>
    envoyer(async () => {
      if (groupe) await source.changerGroupe(groupe.id, { admin, rights });
      else await source.creerGroupe(fournisseur, nom, { admin, rights });
      annoncer("Droits du groupe enregistrés", groupe?.name ?? nom);
      invalider();
      fermer();
    });
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{groupe ? `Droits du groupe « ${groupe.name} »` : "Donner des droits à un groupe"}</LayerDialog.Title>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          {!groupe && (
            <>
              <Select label="Fournisseur" className="w-full" value={fournisseur} onValueChange={(x) => setFournisseur(String(x))} items={Object.fromEntries(vue.group_providers.map((p) => [p.name, p.label]))} />
              <Input label="Groupe" autoComplete="off" spellCheck={false} maxLength={512} value={nom} onChange={(e) => setNom(e.target.value)}
                {...(refus.group ? enErreur(refus.group) : { description: "Tel que le fournisseur l’envoie, casse comprise. La fiche d’un compte liste les groupes reçus." })} />
            </>
          )}
          <Checkbox label="Administrateur : tous les droits" checked={admin} onCheckedChange={(coche) => setAdmin(Boolean(coche))} />
          {!admin && <ChoixDroits droits={vue.rights} choisis={rights} changer={setRights} />}
          <Echec message={message} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={envoi || (!groupe && !nom.trim())} onClick={enregistrer}>Enregistrer</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

const OPERATIONS: Record<string, string> = {
  "account.create": "Compte créé", "account.update": "Compte modifié", "account.password_change": "Mot de passe changé",
  "account.group_rights": "Droits repris des groupes", "authentik.activate": "Gestion des comptes activée",
  "group.create": "Droits donnés à un groupe", "group.update": "Droits d’un groupe modifiés", "group.delete": "Droits d’un groupe retirés",
  "identity.link": "Identité liée", "identity.unlink": "Identité déliée",
  "token.create": "Jeton créé", "token.rotate": "Jeton renouvelé", "token.revoke": "Jeton révoqué",
  "api.device_create": "Appareil ajouté par l’API", "api.device_power": "Commande envoyée par l’API",
  "api.deployment_create": "Installation demandée par l’API", "api.deployment_cancel": "Installation annulée par l’API",
  "api.device_ansible": "Ansible relancé par l’API", "api.remote_add": "Serveur distant ajouté par l’API",
  "api.remote_verify": "Vérification demandée par l’API", "api.remote_run": "Playbook lancé par l’API",
  "application.install": "Installation d’application demandée", "application.update": "Mise à jour d’application demandée",
  "application.backup": "Sauvegarde d’application demandée", "application.reset-access": "Réinitialisation de l’accès demandée",
  "application.rollback": "Retour à une version d’application demandé", "application.recover": "Remise en service d’une application demandée",
  "application.keep_version": "Version d’application conservée", "application.release_version": "Version d’application libérée",
  "application.access": "Accès à l’application remis", "application.restore": "Restauration d’application demandée",
  "application.remove": "Retrait d’application demandé", "application.retry": "Installation d’application relancée",
  "remote.add": "Serveur distant ajouté", "remote.prepare": "Serveur distant préparé", "remote.trust": "Identité du serveur acceptée",
  "remote.identity_declared": "Identité déclarée par le serveur", "remote.identity_changed": "Empreinte différente, serveur bloqué",
  "remote.first_contact": "Première empreinte retenue", "remote.verify": "Vérification demandée", "remote.run": "Playbook lancé",
  "remote.remove": "Serveur distant retiré", "remote.renew_key": "Clé des serveurs distants remplacée",
};

function Journal() {
  const { donnees, erreur } = useLecture(source.journalAcces);
  return donnees ? <ListeAcces journal={donnees} /> : <Attente erreur={erreur} />;
}

export function ListeAcces({ journal }: { journal: JournalAcces }) {
  if (journal.events.length === 0) return <p className="m-0 text-base text-kumo-subtle">Aucun changement enregistré.</p>;
  return (
    <ul className="m-0 list-none p-0 text-base">
      {journal.events.map((e, rang) => (
        <li key={rang} className="flex flex-wrap justify-between gap-x-4 border-t border-kumo-hairline py-2.5 first:border-t-0">
          <span><span className="font-medium">{e.actor}</span> <span className="text-kumo-subtle">{OPERATIONS[e.operation] ?? e.operation} : {e.target}</span></span>
          <span className="text-sm text-kumo-subtle">{quandExact(e.at)}</span>
        </li>
      ))}
    </ul>
  );
}
