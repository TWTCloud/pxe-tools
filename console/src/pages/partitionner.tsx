/** « Partitionner à la main » : les disques de l’appareil, puis ce qui sera écrit, avant de le programmer. */
import { Button, Checkbox, Select } from "@cloudflare/kumo";
import { WarningOctagonIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import type { FicheAppareil, ModeleDepart, VerificationPartition } from "../api/types.ts";
import { ChampConfirmation, LogoFamille, nomAppareil } from "../composants.tsx";
import { EditeurDisques } from "../modeles/disques.tsx";
import { lireRecette } from "../modeles/recette.ts";
import { identiteDite, taille, typeDisque } from "../releve.ts";
import type { ModeleChoix, Reglages } from "./installation.ts";
import { changerRecette, choisirDisque, effacementsProposes, exemples, partirDe, refusPartitionnement, type DisquesDeLAppareil, type Effacements, type Partitionnement, type SystemePartition } from "./partitionnement.ts";
import { CarteChoix, Resume, Retour } from "./pieces-assistant.tsx";

const EFFACEMENTS = { "": "Aucun effacement préalable", partial: "Effacement partiel : début et fin du disque", full: "Effacement complet, plusieurs heures" };

type Depart = ModeleChoix & { modele: ModeleDepart };

export function EtapePartitionnement({ fiche, systeme, departs, disques, plan, autreImage, bandeau, changer, accepterImage, retour, continuer }: {
  fiche: FicheAppareil; systeme: SystemePartition; departs: Depart[]; disques: DisquesDeLAppareil; plan: Partitionnement;
  autreImage: boolean; bandeau: ReactNode; changer: (plan: Partitionnement) => void; accepterImage: (accord: boolean) => void; retour: () => void; continuer: () => void;
}) {
  const releves = fiche.inventory?.disks ?? [];
  const depart = departs.find((m) => m.id === plan.modeleId);
  const demarrage = fiche.inventory?.firmware.boot_mode ?? null;
  const refus = refusPartitionnement(plan.recette, disques.chemins, demarrage, disques.kickstart);
  const connus = releves.filter((d) => disques.chemins.includes(d.path))
    .map((d) => ({ path: d.path, model: d.model ?? "", serial: d.serial ?? "", size_bytes: d.size_bytes ?? 0 }));
  // Les chemins que le modèle prévoit : chacun se pose sur un disque de cet appareil.
  const prevus = depart?.modele.partition_plan ? (lireRecette(depart.modele.partition_plan, "", "")?.disques.map((d) => d.chemin) ?? []) : [];
  const proposes = releves.filter((d) => disques.chemins.includes(d.path)).map((d): [string, string] => [d.path, `${taille(d.size_bytes)}, ${typeDisque(d)} (${d.path})`]);
  const effacer = (valeur: string, mode: string) => {
    const { [valeur]: _ancien, ...reste } = plan.effacements;
    const effacements: Effacements = mode === "partial" || mode === "full" ? { ...reste, [valeur]: mode } : reste;
    changer({ ...plan, effacements });
  };

  return (
    <CarteChoix titre="Comment préparer les disques ?" texte="Ce partitionnement ne concerne que cette installation. Aucun modèle n’est modifié.">
      {bandeau}
      <div className="flex flex-col gap-5">
        {!disques.kickstart && <Select label="Partir de" className="w-full" value={plan.modeleId}
          onValueChange={(v) => {
            accepterImage(false);
            changer(partirDe(departs.find((m) => m.id === v)?.modele, disques));
          }}
          items={{ "": "De zéro, sans modèle", ...Object.fromEntries(departs.map((m) => [m.id, m.remplace ? `${m.nom} (prévu pour ${m.remplace})` : m.nom])) }}
          description={depart ? "Il apporte son compte, son réseau et ses réglages. Ses disques se changent ici." : "Sans modèle : réglages Debian par défaut et réseau automatique (DHCP)."} />}
        {depart?.remplace && (
          <Checkbox checked={autreImage} onCheckedChange={(v) => accepterImage(Boolean(v))} label={`Installer ${systeme.nom} à la place de ${depart.remplace}, cette fois`} />
        )}
        {prevus.length > 0 && (
          <fieldset className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0">
            <legend className="mb-3 p-0 text-base font-medium text-kumo-default">Disques de la recette</legend>
            <p className="m-0 text-sm text-pretty text-kumo-subtle">Chaque disque du modèle se pose sur un disque de cet appareil. Son effacement prévu le suit.</p>
            {plan.recette.disques.map((d, n) => (
              <Select key={n} label={`Disque ${n + 1} de la recette`} className="w-full" value={disques.chemins.includes(d.chemin) ? d.chemin : ""}
                onValueChange={(v) => v && changer(choisirDisque(plan, n, String(v), disques.effacables, depart?.modele.wipes ?? null, prevus[n]))}
                items={{ "": "Choisir…", ...Object.fromEntries(proposes) }}
                {...(prevus[n] ? { description: `Le modèle prévoit ${prevus[n]}.` } : {})} />
            ))}
          </fieldset>
        )}
        <EditeurDisques recette={plan.recette} changer={(recette) => recette && changer(changerRecette(plan, recette))} reference={null} choisirReference={() => {}}
          pourInstaller={{ disques: connus, departs: exemples(disques.chemins, demarrage === "BIOS", disques.kickstart), refus, kickstart: disques.kickstart }} />

        {!disques.kickstart && <fieldset className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0">
          <legend className="mb-3 p-0 text-base font-medium text-kumo-default">Effacer avant d’installer</legend>
          <p className="m-0 text-sm text-pretty text-kumo-subtle">Les disques partitionnés perdent déjà leur contenu. Effacer sert quand une ancienne installation gêne, ou pour un disque qui n’est pas partitionné.</p>
          {releves.map((d) => {
            const valeur = disques.effacables.find((v) => v.startsWith(`${d.path}:`));
            const nom = `${taille(d.size_bytes)}, ${typeDisque(d)} (${d.path})`;
            return valeur ? (
              <Select key={d.path} label={nom} className="w-full" value={plan.effacements[valeur] ?? ""} onValueChange={(v) => effacer(valeur, String(v))} items={EFFACEMENTS} />
            ) : (
              <p key={d.path} className="m-0 text-sm text-kumo-subtle">
                {nom} : identité non vérifiable, ni partitionnable ni effaçable.
              </p>
            );
          })}
          {depart?.modele.wipes && Object.keys(effacementsProposes(depart.modele.wipes, disques.effacables)).some((valeur) => valeur in plan.effacements) && (
            <p className="m-0 text-sm text-kumo-subtle">L’effacement du modèle est proposé ci-dessus : vérifiez-le.</p>
          )}
        </fieldset>}
      </div>
      <Retour vers={retour}>
        <Button variant="primary" disabled={refus.length > 0 || Boolean(depart?.remplace && !autreImage)} onClick={continuer}>Continuer</Button>
      </Retour>
    </CarteChoix>
  );
}

export function EtapeVerificationPartition({ fiche, systeme, modele, reglages: r, verification: v, propres, bandeau, envoi, applications, retour, lancer }: {
  fiche: FicheAppareil; systeme: SystemePartition; modele: ModeleChoix | undefined; reglages: Reglages; verification: VerificationPartition;
  propres: { libelle: string; valeur: string }[]; bandeau: ReactNode; envoi: boolean; applications?: string; retour: () => void; lancer: (redemarrer: boolean) => void;
}) {
  const [accord, setAccord] = useState(false);
  const [mot, setMot] = useState("");
  const [redemarrer, setRedemarrer] = useState(false);
  const perdus = [...new Set([...v.targets.map((t) => t.path), ...v.erase.map((e) => e.path)])].sort();
  const lignes = [
    { libelle: "Appareil", valeur: fiche.hostname && fiche.model ? `${fiche.hostname} (${fiche.vendor} ${fiche.model})` : nomAppareil(fiche) },
    ...(v.hostname !== fiche.hostname ? [{ libelle: "Nouveau nom", valeur: v.hostname }] : []),
    { libelle: "Système", valeur: <span className="flex items-center gap-2"><LogoFamille id={systeme.famille} taille={16} />{systeme.nom}</span> },
    { libelle: "Modèle", valeur: modele?.nom ?? "Aucun, parti de zéro" },
    { libelle: "Compte", valeur: v.account },
    { libelle: "Réseau", valeur: v.network.length > 1 ? <span className="flex flex-col">{v.network.map((ligne) => <span key={ligne}>{ligne}</span>)}</span> : (v.network[0] ?? "Automatique (DHCP)") },
    ...(v.playbook ? [{ libelle: "Ansible", valeur: v.playbook }] : []),
    ...(r.ansible === "off" ? [{ libelle: "Ansible", valeur: "Désactivé pour cette installation" }] : []),
    ...(applications ? [{ libelle: "Applications", valeur: applications }] : []),
    ...(modele?.remplace ? [{ libelle: "Version", valeur: `${systeme.nom} à la place de ${modele.remplace}` }] : []),
  ];
  const pret = accord && (v.erase.length === 0 || mot === "EFFACER");

  return (
    <CarteChoix titre={`Installer ${systeme.nom} ?`} texte="Relisez, puis confirmez. L’installation commencera au prochain démarrage de l’appareil par le réseau.">
      {bandeau}
      <Resume lignes={lignes} />
      {v.network_notes.map((note) => <p key={note} className="mt-2 mb-0 text-sm text-pretty text-kumo-subtle">{note}</p>)}
      {propres.length > 0 && (
        <>
          <h3 className="mt-5 mb-2 text-sm font-medium text-kumo-subtle">Propre à cette installation</h3>
          <Resume lignes={propres} />
        </>
      )}

      <h3 className="mt-5 mb-2 text-sm font-medium text-kumo-subtle">Partitionnement</h3>
      <ul className="donnee m-0 flex list-none flex-col gap-1 p-0 text-sm text-kumo-default">
        {v.partitions.map((ligne) => <li key={ligne} className="break-words">{ligne}</li>)}
      </ul>
      {v.preserved.length > 0 && <p className="mt-2 mb-0 text-sm text-kumo-subtle">Disques conservés, ni partitionnés ni effacés : {v.preserved.join(", ")}</p>}
      <p className="mt-1 mb-0 text-sm text-kumo-subtle">Disque d’amorçage (GRUB) : {v.bootloader ?? "choisi par le programme d’installation"}</p>
      {v.ansible_source && <p className="mt-1 mb-0 text-sm break-all text-kumo-subtle">Sources Ansible approuvées, SHA-256 <code>{v.ansible_source}</code></p>}

      <div className="mt-4 overflow-hidden rounded-xl bg-kumo-danger-tint ring ring-kumo-danger/40">
        <div className="flex gap-3 px-4 py-3.5">
          <WarningOctagonIcon size={20} weight="fill" className="mt-0.5 shrink-0 text-kumo-danger" />
          <div className="min-w-0 flex-1 text-base">
            <p className="m-0 font-semibold text-kumo-default">{perdus.length > 1 ? "Ces disques seront entièrement effacés" : "Ce disque sera entièrement effacé"}</p>
            <ul className="mt-2 mb-0 flex list-none flex-col gap-1 p-0 text-sm text-kumo-default">
              {v.targets.map((t) => <li key={t.path}><span className="donnee">{t.path}</span> · {identiteDite(t, fiche.inventory?.disks ?? [])} · {taille(t.size_mb * 1_000_000)}</li>)}
            </ul>
            {v.erase.length > 0 && (
              <>
                <p className="mt-3 mb-1 text-sm font-medium text-kumo-default">Effacés avant l’installation :</p>
                <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm text-kumo-default">
                  {v.erase.map((e) => <li key={e.path}><span className="donnee">{e.path}</span> · {identiteDite(e, fiche.inventory?.disks ?? [])} · effacement {e.mode === "full" ? "complet" : "partiel"}</li>)}
                </ul>
              </>
            )}
          </div>
        </div>
      </div>

      <div className="mt-5 flex flex-col gap-3">
        {v.erase.length > 0 && <ChampConfirmation mot="EFFACER" suite="pour confirmer l’effacement préalable" valeur={mot} surSaisie={setMot} />}
        {/* « Non » par défaut : la case n’est jamais cochée d’avance. */}
        <Checkbox checked={accord} onCheckedChange={(x) => setAccord(Boolean(x))} label={`J’ai compris que le contenu de ${perdus.join(", ")} sera perdu`} />
        {systeme.type === "debian" && <Checkbox checked={redemarrer} onCheckedChange={(x) => setRedemarrer(Boolean(x))} label="Demander aussi le redémarrage de l’appareil" />}
      </div>
      <Retour vers={retour}>
        <Button variant="destructive" disabled={!pret || envoi} onClick={() => lancer(redemarrer)}>Effacer et installer</Button>
      </Retour>
    </CarteChoix>
  );
}
