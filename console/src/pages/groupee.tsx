/** L’installation groupée : le serveur vérifie d’abord chaque appareil, puis programme ceux qu’il a acceptés. */
import { source } from "@donnees";
import { Banner, Checkbox, Input, LayerDialog, LinkButton, Loader, Select, Switch } from "@cloudflare/kumo";
import { CheckCircleIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { SessionTerminee } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { AppareilResume, ResultatGroupe, SelectionGroupee, VerificationGroupee } from "../api/types.ts";
import { nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { creerGarde, messageDEchec } from "../envoi.ts";
import { taille } from "../releve.ts";
import { lien } from "../route.ts";

const lireModeles = () => source.modelesGroupes();

interface Etat {
  modele: string;
  redemarrer: boolean;
  accord: boolean;
  saisie: string;
  envoi: boolean;
  refus?: string;
  /** La réponse du serveur à la sélection en cours ; changer un choix l’efface. */
  verification?: VerificationGroupee;
  resultat?: ResultatGroupe;
}

const DEPART: Etat = { modele: "", redemarrer: false, accord: false, saisie: "", envoi: false };

export function InstallationGroupee({ appareils, fermer }: { appareils: AppareilResume[]; fermer: () => void }) {
  const { donnees, erreur } = useLecture(lireModeles);
  const [etat, setEtat] = useState<Etat>(DEPART);
  const [garde] = useState(creerGarde);
  const moi = useMoi();
  const { verification, resultat, redemarrer } = etat;
  const modele = etat.modele || (donnees?.models[0]?.id ?? "");

  const selection: SelectionGroupee = { preset_id: modele, machine_ids: appareils.map((a) => a.id), wake_now: redemarrer };
  const prets = verification?.targets.filter((t) => t.state === "ready") ?? [];
  const efface = prets.some((t) => t.pre_wipe.length > 0);
  // La vérification rend les nombres du serveur ; la démonstration nomme ses appareils.
  const appareil = (id: number) => {
    const libelle = verification?.targets.find((t) => t.id === id)?.label;
    return appareils.find((a) => a.id === String(id)) ?? appareils.find((a) => a.hostname === libelle || a.mac === libelle);
  };
  const libelle = (id: number) => verification?.targets.find((t) => t.id === id)?.label ?? `Appareil ${id}`;

  const envoyer = <T,>(appel: () => Promise<T>, reussi: (reponse: T) => Partial<Etat>) => {
    const envoye = garde(appel);
    if (!envoye) return;
    setEtat((e) => ({ ...e, envoi: true, refus: "" }));
    envoye.then(
      (reponse) => setEtat((e) => ({ ...e, envoi: false, ...reussi(reponse) })),
      (refus: Error) => {
        if (refus instanceof SessionTerminee) return;
        setEtat((e) => ({ ...e, envoi: false, refus: messageDEchec(refus) }));
      },
    );
  };

  const verifier = () => envoyer(() => source.verifierGroupee(selection), (reponse) => ({ verification: reponse, accord: false, saisie: "" }));
  const installer = () => {
    const fingerprints = Object.fromEntries(prets.flatMap((t) => (t.fingerprint ? [[String(t.id), t.fingerprint]] : [])));
    envoyer(() => source.installerGroupee({ ...selection, fingerprints, ...(efface ? { erase: "EFFACER" as const } : {}) }), (reponse) => {
      invalider();
      return { resultat: reponse };
    });
  };
  const changer = (choix: Partial<Etat>) => setEtat((e) => ({ ...DEPART, modele: e.modele, redemarrer: e.redemarrer, ...choix }));

  const faits = resultat?.results.filter((r) => r.ok) ?? [];
  const titre = !resultat ? "Installer plusieurs appareils" : faits.length > 1 ? `${faits.length} installations programmées` : faits.length === 1 ? "1 installation programmée" : "Aucune installation programmée";
  const bloque = etat.envoi || !modele || (verification !== undefined && (prets.length === 0 || !etat.accord || (efface && etat.saisie !== "EFFACER")));

  return (
    <LayerDialog.Root open onOpenChange={(o) => !o && !etat.envoi && fermer()}>
      <LayerDialog.Content closeLabel="Fermer" size="lg">
        <LayerDialog.Title>{titre}</LayerDialog.Title>
        <LayerDialog.Description>
          {!resultat ? "Les appareils reçoivent tous Debian avec le même modèle d’installation. Pour un autre système, installez-les un par un."
            : redemarrer ? "Les redémarrages sont demandés. Un appareil qui ne réagit pas est à redémarrer à la main." : "Elles commenceront au démarrage de chaque appareil par le réseau."}
        </LayerDialog.Description>
        <LayerDialog.Body>
          {resultat ? (
            <ul className="m-0 list-none rounded-lg p-0 ring ring-kumo-hairline">
              {resultat.results.map((r) => (
                <li key={r.id} className="flex flex-wrap items-center justify-between gap-3 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                  <span className="flex min-w-0 items-start gap-3">
                    {r.ok ? <CheckCircleIcon size={18} className="mt-0.5 shrink-0 text-kumo-success" /> : <ProhibitIcon size={18} className="mt-0.5 shrink-0 text-kumo-subtle" />}
                    <span className="min-w-0">
                      <span className="block text-base font-medium">{libelle(r.id)}</span>
                      {!r.ok && <span className="block text-sm text-pretty text-kumo-subtle">Non programmée. {r.reason}</span>}
                    </span>
                  </span>
                  {r.ok && appareil(r.id) && (r.action_id && peut(moi, "activity.read")
                    ? <LinkButton href={lien(`/appareils/${appareil(r.id)!.id}/suivi?action=${r.action_id}`)} size="sm" variant="secondary" onClick={fermer}>Suivre</LinkButton>
                    : <LinkButton href={lien(`/appareils/${appareil(r.id)!.id}`)} size="sm" variant="secondary" onClick={fermer}>Voir la fiche</LinkButton>)}
                </li>
              ))}
            </ul>
          ) : (
            <div className="flex flex-col gap-5">
              {!donnees ? (
                erreur ? <p role="alert" className="m-0 text-base text-kumo-danger">{erreur.message}</p> : <div className="flex justify-center"><Loader aria-label="Chargement des modèles" /></div>
              ) : donnees.models.length === 0 ? (
                <p className="m-0 text-base text-kumo-default">Aucun modèle Debian ne permet l’installation groupée. <a href={lien("/systemes/modeles")} className="underline">Ouvrir les modèles</a></p>
              ) : (
                <Select label="Modèle d’installation" className="w-full" value={modele} onValueChange={(v) => changer({ modele: String(v) })}
                  items={Object.fromEntries(donnees.models.map((m) => [m.id, m.version || m.series ? `${m.name} (${m.version || m.series})` : m.name]))} />
              )}
              <ul className="m-0 list-none rounded-lg p-0 ring ring-kumo-hairline">
                {!verification
                  ? appareils.map((a) => <li key={a.id} className="border-t border-kumo-hairline px-4 py-3 text-base font-medium first:border-t-0">{nomAppareil(a)}</li>)
                  : verification.targets.map((t) => (
                      <li key={t.id} className="flex items-start gap-3 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                        {t.state === "ready" ? <CheckCircleIcon size={18} className="mt-0.5 shrink-0 text-kumo-success" /> : <ProhibitIcon size={18} className="mt-0.5 shrink-0 text-kumo-subtle" />}
                        <span className="min-w-0 flex-1">
                          <span className="block text-base font-medium">{t.label}</span>
                          <span className="block text-sm text-pretty text-kumo-subtle">
                            {t.state === "ready"
                              ? `${t.disks.map((d) => `${d.path} (${d.serial}, ${taille(d.size_mb * 1e6)})`).join(", ")} : ${t.disks.length > 1 ? "ces disques seront effacés" : "ce disque sera effacé"}.`
                              : t.reasons.join(" ")}
                          </span>
                          {t.pre_wipe.map((d) => <span key={d.name} className="block text-sm text-pretty text-kumo-subtle">Effacement préalable {d.mode === "full" ? "complet, plusieurs heures" : "partiel"} : {d.name}.</span>)}
                          {t.network_lines.map((ligne) => <span key={ligne} className="block text-sm text-pretty text-kumo-subtle">Réseau : {ligne}</span>)}
                        </span>
                        {t.state === "adapt" && appareil(t.id) && <LinkButton href={lien(`/appareils/${appareil(t.id)!.id}/installer`)} size="sm" variant="secondary">Installer seul</LinkButton>}
                      </li>
                    ))}
              </ul>
              {/* Le choix du redémarrage fait partie de ce qui est vérifié : le changer demande une nouvelle vérification. */}
              <Switch label="Demander le redémarrage de ces appareils" checked={redemarrer} onCheckedChange={(v) => changer({ redemarrer: v })} />
              {verification && prets.length > 0 && (
                <>
                  <Checkbox checked={etat.accord} onCheckedChange={(v) => setEtat((e) => ({ ...e, accord: Boolean(v) }))}
                    label={prets.length > 1 ? `J’accepte que les disques de ces ${prets.length} appareils soient effacés` : "J’accepte que le disque de cet appareil soit effacé"} />
                  {efface && <Input label="Saisissez EFFACER pour confirmer l’effacement préalable" value={etat.saisie} onChange={(e) => setEtat((avant) => ({ ...avant, saisie: e.target.value }))} autoComplete="off" spellCheck={false} />}
                </>
              )}
              {verification && prets.length === 0 && <Banner size="sm" variant="alert" title="Aucun appareil ne peut être programmé avec ce modèle." />}
              {etat.refus && <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{etat.refus}</p>}
            </div>
          )}
        </LayerDialog.Body>
        {!resultat && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action variant={verification ? "destructive" : "primary"} disabled={bloque} onClick={verification ? installer : verifier}>
              {!verification ? "Vérifier avant d’installer" : `Effacer et installer ${prets.length} ${prets.length > 1 ? "appareils" : "appareil"}`}
            </LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
