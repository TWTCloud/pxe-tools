/** Toutes les actions qui touchent un appareil : une confirmation, un effet annoncé, un retour. */
import { source } from "@donnees";
import { Button, Checkbox, Collapsible, Input, InputArea, Loader, Radio, Select, Switch, cn } from "@cloudflare/kumo";
import { CaretRightIcon } from "@phosphor-icons/react";
import { useCallback, useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { AppareilResume, DisqueAppareil, Effacement, EtatAppareil, FicheAppareil, ModeTest, Presence, TestDisques } from "../api/types.ts";
import { Confirmation, nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { annoncer } from "../messages.ts";
import { lignesPartitions, taille, typeDisque } from "../releve.ts";
import { aller } from "../route.ts";

export type DemandeAction =
  | { nom: "redemarrer" | "arreter" | "inventaire" | "secours" | "quitter-secours"; appareil: AppareilResume }
  | { nom: "tester" | "modele"; appareil: FicheAppareil }
  /** `reparer` : le chemin d’un disque à réécrire en entier, choisi d’avance avec son test en écriture. */
  | { nom: "effacer"; appareil: FicheAppareil; reparer?: string | undefined }
  | { nom: "supprimer"; appareils: AppareilResume[]; apres?: () => void };

export type NomAction = DemandeAction["nom"];

const EN_COURS: EtatAppareil[] = ["installation", "inventaire", "effacement", "diagnostic"];

/**
 * Ce que le moteur refuse selon l’état, pour la liste qui ne reçoit pas les refus : une installation prévue laisse
 * encore redémarrer et arrêter. La fiche, elle, suit les actions calculées par le serveur.
 */
export function actionsRefusees(a: { display_state: EtatAppareil; presence: Presence | null }) {
  const alimentation = [...EN_COURS, "attendu", "inconnu"].includes(a.display_state);
  const autres = alimentation || a.display_state === "programmee" || a.presence?.kind === "rescue";
  return { alimentation, autres };
}

/** « de labo-01 », « d’atelier-03 ». */
export const de = (nom: string): string => (/^[aeiouyàâéèêîïôûh]/i.test(nom) ? `d’${nom}` : `de ${nom}`);

/** Le moteur vise un disque par son chemin et son identité : sans identité valide, il ne peut pas être désigné. */
export function disquesVisables(a: Pick<FicheAppareil, "inventory">): { valeur: string; disque: DisqueAppareil }[] {
  return (a.inventory?.disks ?? []).flatMap((disque) =>
    disque.identity.status === "valid" && disque.identity.value
      ? [{ valeur: `${disque.path}:${disque.identity.value}`, disque }]
      : [],
  );
}

const nomDisque = (d: DisqueAppareil) => `${taille(d.size_bytes)}, ${typeDisque(d)} (${d.path})`;

export function FenetreAction({ demande, fermer }: { demande: DemandeAction | null; fermer: () => void }) {
  // La dernière demande reste affichée pendant l’animation de fermeture.
  const [derniere, setDerniere] = useState(demande);
  const [ouverture, setOuverture] = useState(0);
  const [avant, setAvant] = useState(demande);
  if (demande !== avant) {
    setAvant(demande);
    if (demande) {
      setDerniere(demande);
      // Une nouvelle ouverture repart d’un formulaire vierge ; une relecture de la fiche, non.
      if (!avant) setOuverture((n) => n + 1);
    }
  }
  const active = demande ?? derniere;
  if (!active) return null;
  const commun = { ouvert: demande !== null, fermer };

  if (active.nom === "supprimer") return <Suppression key={ouverture} {...commun} appareils={active.appareils} {...(active.apres ? { apres: active.apres } : {})} />;
  // La fiche se relit toutes les 5 s : le formulaire suit les disques du dernier relevé.
  if (active.nom === "tester") return <Test key={ouverture} {...commun} appareil={active.appareil} />;
  if (active.nom === "effacer") return <Effacer key={ouverture} {...commun} appareil={active.appareil} reparer={active.reparer} />;
  if (active.nom === "modele") return <Modele key={ouverture} {...commun} appareil={active.appareil} />;

  const { appareil, nom } = active;
  const appele = nomAppareil(appareil);
  const commander = (commande: Parameters<typeof source.commander>[1], titre: string) => async () => {
    const { queued_for } = await source.commander(appareil.id, commande);
    annoncer(titre, queued_for === "device" ? `${appele} recevra l’instruction à son prochain contact.` : appele);
    invalider();
  };

  switch (nom) {
    case "redemarrer":
      return (
        <Confirmation {...commun} titre={`Redémarrer ${appele} ?`} action="Redémarrer" surAction={commander("reboot", "Redémarrage demandé")}
          texte="PXE Tools demande à l’appareil de redémarrer, ou le réveille s’il est éteint. Cela ne marche pas toujours : sans réaction, redémarrez-le à la main. Ses programmes en cours seront fermés, ses disques ne sont pas modifiés." />
      );
    case "arreter":
      return (
        <Confirmation {...commun} danger titre={`Arrêter ${appele} ?`} action="Arrêter" surAction={commander("shutdown", "Arrêt demandé")}
          texte="PXE Tools demande à l’appareil de s’éteindre. S’il ne répond pas à distance, éteignez-le à la main. Il restera éteint jusqu’à ce que quelqu’un le rallume." />
      );
    case "inventaire":
      return (
        <Confirmation {...commun} titre={`Refaire l’inventaire ${de(appele)} ?`} action="Refaire l’inventaire" surAction={commander("rediscover", "Inventaire demandé")}
          texte="PXE Tools essaie de redémarrer l’appareil par le réseau, puis relit son matériel. S’il ne redémarre pas, faites-le à la main. La demande ne s’annule pas. Les disques ne sont pas modifiés." />
      );
    case "secours":
      return (
        <Confirmation {...commun} titre={`Démarrer ${appele} en mode récupération ?`} action="Démarrer en récupération" surAction={commander("rescue", "Mode récupération demandé")}
          texte="Au prochain démarrage par le réseau, l’appareil lancera un petit système de secours, sans toucher à ses disques. PXE Tools essaie de le redémarrer ; sans réaction, faites-le à la main. Il y reviendra à chaque démarrage, jusqu’à ce que vous quittiez ce mode." />
      );
    case "quitter-secours":
      return (
        <Confirmation {...commun} titre="Quitter le mode récupération ?" action="Quitter ce mode" surAction={commander("rescue-exit", "Mode récupération quitté")}
          texte="L’appareil retrouvera son système habituel au prochain démarrage. PXE Tools ne le redémarre pas : faites-le à la main, ou demandez un redémarrage." />
      );
  }
}

type PropsFenetre = { ouvert: boolean; fermer: () => void };

function Suppression({ ouvert, fermer, appareils, apres }: PropsFenetre & { appareils: AppareilResume[]; apres?: () => void }) {
  const [saisie, setSaisie] = useState("");
  const plusieurs = appareils.length > 1;
  const operation = appareils.some((a) => a.display_state === "programmee" || EN_COURS.includes(a.display_state));
  const seul = appareils[0];
  const supprimer = async () => {
    const { deleted, in_progress, missing } = await source.supprimerAppareils(appareils.map((a) => a.id));
    const details = [
      `${deleted} fiche${deleted > 1 ? "s" : ""} retirée${deleted > 1 ? "s" : ""}`,
      ...(in_progress ? [`dont ${in_progress} avec une opération en cours ou prévue`] : []),
      ...(missing ? [`${missing} déjà absente${missing > 1 ? "s" : ""}`] : []),
    ].join(", ");
    apres?.();
    aller("/appareils");
    annoncer(plusieurs ? "Appareils supprimés" : "Appareil supprimé", `${details}.`);
    invalider();
  };
  return (
    <Confirmation ouvert={ouvert} fermer={fermer} danger bloque={saisie !== "SUPPRIMER"} action="Supprimer" surAction={supprimer}
      titre={plusieurs ? `Supprimer ${appareils.length} appareils ?` : `Supprimer ${seul ? nomAppareil(seul) : "l’appareil"} ?`}
      texte="PXE Tools oublie l’appareil et son historique. L’ordinateur lui-même n’est pas modifié ; il réapparaîtra s’il démarre à nouveau par le réseau.">
      {plusieurs && <p className="mt-0 mb-4 text-base text-kumo-default">{appareils.map(nomAppareil).join(", ")}</p>}
      {operation && <p className="mt-0 mb-4 text-base font-medium text-pretty text-kumo-default">Une opération est en cours ou prévue. La suppression retire aussi son suivi, sans rien arrêter sur l’appareil.</p>}
      <Input label="Saisissez SUPPRIMER pour confirmer" value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
    </Confirmation>
  );
}

const LECTURES = {
  smart_short: "Court (SMART), quelques minutes",
  smart_long: "Long (SMART), plusieurs heures sur un grand disque",
  badblocks_quick_ro: "Lecture de la surface",
  badblocks_long_ro: "Lecture approfondie de la surface",
} satisfies Partial<Record<ModeTest, string>>;
const ECRITURES = {
  badblocks_fixed_rw: "Écriture avec motif fixe",
  badblocks_quick_rw: "Écriture avec motif aléatoire",
  badblocks_long_rw: "Écriture avec plusieurs motifs",
} satisfies Partial<Record<ModeTest, string>>;
const EFFACEMENTS = { partial: "Rapide : début et fin du disque", full: "Complet : tout le disque, plusieurs heures" };

type Lecture = keyof typeof LECTURES;

const SANS_DISQUE = "Aucun disque de cet appareil ne peut être désigné sans se tromper : sans numéro de série ni WWID, un disque doit être le seul de l’appareil.";

function Test({ ouvert, fermer, appareil }: PropsFenetre & { appareil: FicheAppareil }) {
  const disques = disquesVisables(appareil);
  const tous = disques.map((d) => d.valeur);
  const [retires, setRetires] = useState<string[]>([]);
  const [test, setTest] = useState<Lecture>("smart_short");
  const [apres, setApres] = useState<"auto" | NonNullable<TestDisques["post_action"]>>("auto");
  const [avance, setAvance] = useState(false);
  const [parDisque, setParDisque] = useState(false);
  const [modes, setModes] = useState<Record<string, Lecture>>({});
  const [execution, setExecution] = useState("suite");
  const choisis = disques.filter((d) => !retires.includes(d.valeur));

  const lancer = async () => {
    await source.testerDisques(appareil.id, {
      disks: choisis.map((d) => ({ disk: d.valeur, mode: parDisque ? (modes[d.valeur] ?? test) : test })),
      parallel: execution === "parallele",
      ...(apres === "auto" ? {} : { post_action: apres }),
    });
    annoncer("Test demandé", nomAppareil(appareil));
    invalider();
  };

  return (
    <Confirmation
      ouvert={ouvert} fermer={fermer} bloque={choisis.length === 0} titre={`Tester les disques ${de(nomAppareil(appareil))}`} action="Lancer le test" surAction={lancer}
      texte="PXE Tools essaie de redémarrer l’appareil, qui reste indisponible pendant le test. S’il ne redémarre pas, faites-le à la main. Ces tests lisent les disques sans rien effacer ; ceux qui écrivent sont dans « Effacer des disques »."
    >
      <div className="flex flex-col gap-5">
        {disques.length === 0 ? <p className="m-0 text-base text-kumo-default">{SANS_DISQUE}</p> : (
          <Checkbox.Group legend="Disques à tester" value={choisis.map((d) => d.valeur)} allValues={tous} onValueChange={(v) => setRetires(tous.filter((d) => !v.includes(d)))}>
            {disques.map((d) => <Checkbox.Item key={d.valeur} value={d.valeur} label={nomDisque(d.disque)} />)}
          </Checkbox.Group>
        )}
        {!parDisque && (
          <Radio.Group legend="Test" value={test} onValueChange={(v) => setTest(v as Lecture)}>
            {(Object.keys(LECTURES) as Lecture[]).map((t) => <Radio.Item key={t} value={t} label={LECTURES[t]} />)}
          </Radio.Group>
        )}
        <Select
          label="Quand c’est fini" className="w-full" value={apres} onValueChange={(v) => setApres(v as typeof apres)}
          items={{ auto: "Automatique", reboot: "Le redémarrer", poweroff: "L’éteindre", ...(appareil.presence?.kind === "waiting" ? { wait: "Le laisser allumé, en attente" } : {}) }}
          description="En automatique, un appareil qui attendait une instruction reste allumé. Sinon, un appareil installé redémarre et les autres s’éteignent."
        />
        {disques.length > 1 && (
          <Collapsible.Root open={avance} onOpenChange={setAvance}>
            <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Avancé</Button>} />
            <Collapsible.Panel>
              <div className="flex flex-col gap-4 pt-3 pb-1">
                <Radio.Group legend="Ordre" value={execution} onValueChange={(v) => setExecution(String(v))}>
                  <Radio.Item value="suite" label="Un disque après l’autre" />
                  <Radio.Item value="parallele" label="Tous les disques en même temps" />
                </Radio.Group>
                <Switch label="Choisir un test différent pour chaque disque" checked={parDisque} onCheckedChange={setParDisque} />
                {parDisque && choisis.map((d) => (
                  <Select key={d.valeur} label={nomDisque(d.disque)} size="sm" className="w-full" value={modes[d.valeur] ?? test} onValueChange={(v) => setModes((m) => ({ ...m, [d.valeur]: v as Lecture }))} items={LECTURES} />
                ))}
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
        )}
      </div>
    </Confirmation>
  );
}

/** Le motif fixe sur un disque à plateaux, le motif aléatoire sur une mémoire flash. */
export const modeReparation = (d: Pick<DisqueAppareil, "rotational">): ModeTest => (d.rotational ? "badblocks_fixed_rw" : "badblocks_quick_rw");

function contenu(d: DisqueAppareil): string {
  const lignes = lignesPartitions(d).map((p) => p.contenu);
  if (lignes.length) return `Contient : ${lignes.join(", ")}.`;
  return d.filesystem_status === "available" ? "Aucun fichier détecté." : "Contenu non lu.";
}

/** Effacer et « tester en écrivant » détruisent tous deux les données : la même fenêtre, avec son mot à saisir. */
function Effacer({ ouvert, fermer, appareil, reparer }: PropsFenetre & { appareil: FicheAppareil; reparer?: string | undefined }) {
  const disques = disquesVisables(appareil);
  const vise = disques.find((d) => d.disque.path === reparer);
  const [operation, setOperation] = useState<"effacer" | "ecrire">(vise ? "ecrire" : "effacer");
  const [choix, setChoix] = useState<Record<string, string>>(() => (vise ? { [vise.valeur]: modeReparation(vise.disque) } : {}));
  const [apres, setApres] = useState<NonNullable<TestDisques["post_action"]>>("poweroff");
  const [ensemble, setEnsemble] = useState(false);
  const [saisie, setSaisie] = useState("");
  const methodes: Record<string, string> = operation === "effacer" ? EFFACEMENTS : ECRITURES;
  const parDefaut = Object.keys(methodes)[0]!;
  // Un disque disparu d’un nouveau relevé ne part pas avec la demande.
  const choisis = disques.filter((d) => choix[d.valeur] !== undefined);
  const nombre = `${choisis.length} disque${choisis.length > 1 ? "s" : ""}`;
  const mot = operation === "effacer" ? "EFFACER" : "DETRUIRE";

  const changer = (suivante: typeof operation) => {
    const premiere = Object.keys(suivante === "effacer" ? EFFACEMENTS : ECRITURES)[0]!;
    setOperation(suivante);
    setChoix((c) => Object.fromEntries(Object.keys(c).map((disque) => [disque, premiere])));
    setSaisie("");
    if (suivante === "effacer" && apres === "wait") setApres("poweroff");
  };
  const cocher = (disque: string, coche: boolean) =>
    setChoix((c) => {
      const { [disque]: _ancien, ...reste } = c;
      return coche ? { ...reste, [disque]: parDefaut } : reste;
    });

  const lancer = async () => {
    if (operation === "effacer") {
      await source.effacerDisques(appareil.id, {
        targets: choisis.map((d) => ({ disk: d.valeur, mode: choix[d.valeur] as "partial" | "full" })),
        post_action: apres as NonNullable<Effacement["post_action"]>,
        confirm: "EFFACER",
      });
      annoncer("Effacement demandé", `${nomAppareil(appareil)}. Il ne s’annule pas.`);
    } else {
      await source.testerDisques(appareil.id, {
        disks: choisis.map((d) => ({ disk: d.valeur, mode: choix[d.valeur] as ModeTest })),
        parallel: ensemble && choisis.length > 1,
        post_action: apres,
        confirm: "DETRUIRE",
      });
      annoncer("Test en écriture demandé", nomAppareil(appareil));
    }
    invalider();
  };

  return (
    <Confirmation
      ouvert={ouvert} fermer={fermer} danger bloque={choisis.length === 0 || saisie !== mot} titre={`Effacer des disques ${de(nomAppareil(appareil))}`}
      texte="PXE Tools redémarre l’appareil dès qu’il le peut, et les fichiers des disques choisis sont perdus pour de bon. S’il ne redémarre pas, faites-le à la main."
      action={choisis.length === 0 ? "Effacer" : operation === "effacer" ? `Effacer ${nombre}` : `Tester et effacer ${nombre}`}
      surAction={lancer}
    >
      <div className="flex flex-col gap-5">
        <Radio.Group legend="Que faire ?" value={operation} onValueChange={(v) => changer(v as typeof operation)}>
          <Radio.Item value="effacer" label="Effacer. Cela ne s’annule pas." />
          <Radio.Item value="ecrire" label="Tester en écrivant. Les données sont détruites aussi." />
        </Radio.Group>
        <fieldset className="m-0 flex min-w-0 flex-col gap-2.5 border-0 p-0">
          <legend className="mb-2.5 p-0 text-base font-medium text-kumo-default">Disques concernés</legend>
          {disques.length === 0 && <p className="m-0 text-base text-kumo-default">{SANS_DISQUE}</p>}
          {disques.map(({ valeur, disque }) => {
            const methode = choix[valeur];
            return (
              <div key={valeur} className={cn("rounded-lg p-3 ring", methode ? "ring-kumo-contrast" : "ring-kumo-hairline")}>
                <Checkbox label={`${taille(disque.size_bytes)}, ${typeDisque(disque)}`} checked={methode !== undefined} onCheckedChange={(v) => cocher(valeur, v)} />
                <p className="mt-1 mb-0 text-sm text-pretty text-kumo-subtle">{[disque.model, `(${disque.path})`].filter(Boolean).join(" ")}. {contenu(disque)}</p>
                {methode !== undefined && <Select aria-label={`Méthode pour ${disque.path}`} size="sm" className="mt-2 w-full" value={methode} onValueChange={(v) => setChoix((c) => ({ ...c, [valeur]: String(v) }))} items={methodes} />}
              </div>
            );
          })}
        </fieldset>
        {operation === "ecrire" && choisis.length > 1 && <Switch label="Tester tous les disques en même temps" checked={ensemble} onCheckedChange={setEnsemble} />}
        <Select label="Quand c’est fini" className="w-full" value={apres} onValueChange={(v) => setApres(v as typeof apres)}
          items={{ poweroff: "Éteindre l’appareil", reboot: "Le redémarrer", ...(operation === "ecrire" && appareil.presence?.kind === "waiting" ? { wait: "Le laisser allumé, en attente" } : {}) }} />
        <Input label={`Saisissez ${mot} pour confirmer`} value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
      </div>
    </Confirmation>
  );
}

/** La dernière installation devient un modèle, sans secret ni disque de cet appareil. */
function Modele({ ouvert, fermer, appareil }: PropsFenetre & { appareil: FicheAppareil }) {
  const moi = useMoi();
  const lire = useCallback(() => source.modelePropose(appareil.id), [appareil.id]);
  const { donnees: reprise, erreur } = useLecture(lire);
  const [nom, setNom] = useState("");
  // Nul tant que rien n’est saisi : les clés de l’installation restent proposées.
  const [saisies, setSaisies] = useState<string | null>(null);
  const cles = saisies ?? reprise?.admin_user_pubkeys ?? "";

  const enregistrer = async () => {
    const { id } = await source.enregistrerModele(appareil.id, { name: nom.trim(), admin_user_pubkeys: cles });
    annoncer("Modèle enregistré", nom.trim());
    invalider();
    if (peut(moi, "presets.read")) aller(`/systemes/modeles/${id}`);
  };
  const lignes = reprise ? [
    ["Système", `Debian · ${reprise.series}`],
    ["Partitionnement", reprise.layout],
    ["Compte", reprise.account],
    ["Réseau", reprise.network],
    ...(reprise.playbook ? [["Playbook", reprise.playbook]] : reprise.playbook_dropped ? [["Playbook", "non repris : il n’est plus dans le profil validé"]] : []),
    ...(reprise.settings ? [["Réglages Debian", "ceux qui s’écartent des valeurs par défaut"]] : []),
  ] : [];

  return (
    <Confirmation ouvert={ouvert} fermer={fermer} titre="Enregistrer comme modèle" action="Enregistrer le modèle" bloque={!reprise || !nom.trim()} surAction={enregistrer}
      texte={`Le modèle reprend le partitionnement et les réglages de la dernière installation demandée pour ${nomAppareil(appareil)}. Il ne contient aucun mot de passe, et ni les effacements ni les numéros de série des disques.`}>
      {!reprise ? (erreur ? <p role="alert" className="m-0 text-base text-kumo-danger">{erreur.message}</p> : <Loader aria-label="Chargement" />) : (
        <div className="flex flex-col gap-5">
          <dl className="m-0 flex flex-col gap-1.5 text-base">
            {lignes.map(([libelle, valeur]) => (
              <div key={libelle} className="flex gap-4"><dt className="w-32 shrink-0 text-kumo-subtle">{libelle}</dt><dd className="m-0 min-w-0 flex-1 break-words">{valeur}</dd></div>
            ))}
          </dl>
          <Input label="Nom du modèle" maxLength={100} value={nom} onChange={(e) => setNom(e.target.value)} autoComplete="off" />
          <InputArea label="Clés SSH publiques (facultatif)" className="font-mono" rows={3} maxLength={8192} value={cles} onChange={(e) => setSaisies(e.target.value)} spellCheck={false}
            description="Une clé par ligne. Sans clé, le mot de passe du compte est demandé à chaque installation, et le modèle n’est pas proposé en réinstallation groupée." />
        </div>
      )}
    </Confirmation>
  );
}
