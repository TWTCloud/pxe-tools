/** Toutes les actions qui touchent un appareil : une confirmation, un effet annoncé, un retour. */
import { Button, Checkbox, Collapsible, Input, Radio, Select, Switch, cn } from "@cloudflare/kumo";
import { CaretRightIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Confirmation } from "../composants.tsx";
import type { Appareil } from "../donnees.ts";
import { de, annoncer, commander, demander, majAppareil, effacer, nomAppareil, refaireInventaire, supprimerAppareils, tester } from "../magasin.ts";
import { aller } from "../route.ts";

export type NomAction = "redemarrer" | "arreter" | "inventaire" | "secours" | "quitter-secours" | "supprimer" | "effacer" | "tester";

export interface DemandeAction {
  nom: NomAction;
  appareils: Appareil[];
}

const EN_COURS = ["installation", "inventaire", "effacement", "diagnostic"];

/** Ce que le moteur refuse selon l’état : une installation prévue laisse encore redémarrer et arrêter. */
export function actionsRefusees(a: Appareil) {
  const alimentation = [...EN_COURS, "attendu", "inconnu"].includes(a.etat);
  const autres = alimentation || a.etat === "programmee" || Boolean(a.secours);
  return { alimentation, autres };
}

export function FenetreAction({ demande, fermer }: { demande: DemandeAction | null; fermer: () => void }) {
  const [derniere, setDerniere] = useState<DemandeAction | null>(demande);
  const [saisie, setSaisie] = useState("");
  useEffect(() => {
    if (demande) {
      setDerniere(demande);
      setSaisie("");
    }
  }, [demande]);

  const active = demande ?? derniere;
  const appareil = active?.appareils[0];
  if (!active || !appareil) return null;
  const nom = nomAppareil(appareil);
  const commun = { ouvert: demande !== null, fermer };

  switch (active.nom) {
    case "redemarrer":
      return (
        <Confirmation {...commun} titre={`Redémarrer ${nom} ?`} texte="TWT Deploy demande à l’appareil de redémarrer, ou le réveille s’il est éteint. Cela ne marche pas toujours : sans réaction, redémarrez-le à la main. Ses programmes en cours seront fermés, ses disques ne sont pas modifiés." action="Redémarrer"
          surAction={() => { commander(appareil.id, "Redémarrage demandé", "S’il ne redémarre pas dans quelques minutes, faites-le à la main."); annoncer("Redémarrage demandé", nom); }} />
      );
    case "arreter":
      return (
        <Confirmation {...commun} titre={`Arrêter ${nom} ?`} texte="TWT Deploy demande à l’appareil de s’éteindre. S’il ne répond pas à distance, éteignez-le à la main. Il restera éteint jusqu’à ce que quelqu’un le rallume." action="Arrêter" danger
          surAction={() => { commander(appareil.id, "Arrêt demandé", "S’il reste allumé, éteignez-le à la main."); annoncer("Arrêt demandé", nom); }} />
      );
    case "inventaire":
      return (
        <Confirmation {...commun} titre={`Refaire l’inventaire ${de(nom)} ?`} texte="TWT Deploy essaie de redémarrer l’appareil par le réseau, puis relit son matériel. S’il ne redémarre pas, faites-le à la main. La demande ne s’annule pas. Les disques ne sont pas modifiés." action="Refaire l’inventaire"
          surAction={() => { refaireInventaire(appareil.id); annoncer("Inventaire demandé", nom, "info"); }} />
      );
    case "secours":
      return (
        <Confirmation {...commun} titre={`Démarrer ${nom} en mode récupération ?`} texte="Au prochain démarrage par le réseau, l’appareil lancera un petit système de secours, sans toucher à ses disques. TWT Deploy essaie de le redémarrer ; sans réaction, faites-le à la main. Il y reviendra à chaque démarrage, jusqu’à ce que vous quittiez ce mode." action="Démarrer en récupération"
          surAction={() => { majAppareil(appareil.id, { secours: true }); demander(appareil.id, null); annoncer("Mode récupération demandé", nom); }} />
      );
    case "quitter-secours":
      return (
        <Confirmation {...commun} titre="Quitter le mode récupération ?" texte="L’appareil retrouvera son système habituel au prochain démarrage. TWT Deploy ne le redémarre pas : faites-le à la main, ou demandez un redémarrage." action="Quitter ce mode"
          surAction={() => { majAppareil(appareil.id, { secours: false }); annoncer("Mode récupération quitté", nom); }} />
      );
    case "tester":
      return <Test {...commun} appareil={appareil} />;
    case "effacer":
      return <Effacement {...commun} appareil={appareil} />;
    case "supprimer": {
      const plusieurs = active.appareils.length > 1;
      const operation = active.appareils.some((a) => a.etat === "programmee" || EN_COURS.includes(a.etat));
      return (
        <Confirmation {...commun} danger bloque={saisie !== "SUPPRIMER"} action="Supprimer"
          titre={plusieurs ? `Supprimer ${active.appareils.length} appareils ?` : `Supprimer ${nom} ?`}
          texte="TWT Deploy oublie l’appareil et son historique. L’ordinateur lui-même n’est pas modifié ; il réapparaîtra s’il démarre à nouveau par le réseau."
          surAction={() => {
            supprimerAppareils(active.appareils.map((a) => a.id));
            aller("/appareils");
            const actifs = active.appareils.filter((a) => a.etat === "programmee" || EN_COURS.includes(a.etat)).length;
            annoncer(plusieurs ? "Appareils supprimés" : "Appareil supprimé", plusieurs ? `${active.appareils.length} fiches retirées${actifs ? `, dont ${actifs} avec une opération en cours ou prévue` : ""}.` : nom);
          }}>
          {plusieurs && <p className="mt-0 mb-4 text-base text-kumo-default">{active.appareils.map(nomAppareil).join(", ")}</p>}
          {operation && <p className="mt-0 mb-4 text-base font-medium text-pretty text-kumo-default">Une opération est en cours ou prévue. La suppression retire aussi son suivi, sans rien arrêter sur l’appareil.</p>}
          <Input label="Saisissez SUPPRIMER pour confirmer" value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
        </Confirmation>
      );
    }
  }
}

type PropsDisques = { ouvert: boolean; fermer: () => void; appareil: Appareil };

const TESTS = {
  smart_court: "Court (SMART), quelques minutes",
  smart_long: "Long (SMART), plusieurs heures sur un grand disque",
  surface: "Lecture de la surface",
  surface_longue: "Lecture approfondie de la surface",
};
type NomTest = keyof typeof TESTS;

function Test({ ouvert, fermer, appareil }: PropsDisques) {
  const tous = appareil.disques.map((d) => d.id);
  const [disques, setDisques] = useState<string[]>(tous);
  const [test, setTest] = useState<NomTest>("smart_court");
  const [apres, setApres] = useState("auto");
  const [avance, setAvance] = useState(false);
  const [parDisque, setParDisque] = useState(false);
  const [modes, setModes] = useState<Record<string, NomTest>>({});
  const [execution, setExecution] = useState("suite");
  // La fenêtre reste montée pour son animation de fermeture : le formulaire repart de zéro à chaque ouverture.
  useEffect(() => {
    if (!ouvert) return;
    setDisques(appareil.disques.map((d) => d.id)); setTest("smart_court"); setApres("auto"); setAvance(false); setParDisque(false); setModes({}); setExecution("suite");
  }, [ouvert]);
  const choisis = appareil.disques.filter((d) => disques.includes(d.id));
  return (
    <Confirmation
      ouvert={ouvert} fermer={fermer} bloque={disques.length === 0} titre={`Tester les disques ${de(nomAppareil(appareil))}`} action="Lancer le test"
      texte="TWT Deploy essaie de redémarrer l’appareil, qui reste indisponible pendant le test. S’il ne redémarre pas, faites-le à la main. Ces tests lisent les disques sans rien effacer ; ceux qui écrivent sont dans « Effacer des disques »."
      surAction={() => {
        const choix = Object.fromEntries(choisis.map((d) => [d.id, TESTS[parDisque ? (modes[d.id] ?? test) : test]]));
        tester(appareil.id, choix, apres, `Test ${de(choisis.length > 1 ? `${choisis.length} disques` : `disque ${choisis[0]?.chemin ?? ""}`)}`);
        annoncer("Test demandé", nomAppareil(appareil));
        aller(`/appareils/${appareil.id}/operation`);
      }}
    >
      <div className="flex flex-col gap-5">
        <Checkbox.Group legend="Disques à tester" value={disques} allValues={tous} onValueChange={setDisques}>
          {appareil.disques.map((d) => <Checkbox.Item key={d.id} value={d.id} label={`${d.taille}, ${d.type} (${d.chemin})`} />)}
        </Checkbox.Group>
        {!parDisque && (
          <Radio.Group legend="Test" value={test} onValueChange={(v) => setTest(v as NomTest)}>
            {(Object.keys(TESTS) as NomTest[]).map((t) => <Radio.Item key={t} value={t} label={TESTS[t]} />)}
          </Radio.Group>
        )}
        <Select
          label="Quand c’est fini" className="w-full" value={apres} onValueChange={(v) => setApres(String(v))}
          items={{ auto: "Automatique", redemarrer: "Le redémarrer", eteindre: "L’éteindre", ...(appareil.attente !== undefined ? { attendre: "Le laisser allumé, en attente" } : {}) }}
          description="En automatique, un appareil qui attendait une instruction reste allumé. Sinon, un appareil installé redémarre et les autres s’éteignent."
        />
        {appareil.disques.length > 1 && (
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
                  <Select key={d.id} label={`${d.taille}, ${d.type} (${d.chemin})`} size="sm" className="w-full" value={modes[d.id] ?? test} onValueChange={(v) => setModes((m) => ({ ...m, [d.id]: v as NomTest }))} items={TESTS} />
                ))}
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
        )}
      </div>
    </Confirmation>
  );
}

const METHODES = {
  effacer: { partiel: "Rapide : début et fin du disque", complet: "Complet : tout le disque, plusieurs heures" },
  ecrire: { fixe: "Écriture avec motif fixe", aleatoire: "Écriture avec motif aléatoire", motifs: "Écriture avec plusieurs motifs" },
};

function Effacement({ ouvert, fermer, appareil }: PropsDisques) {
  const [operation, setOperation] = useState<keyof typeof METHODES>("effacer");
  const [choix, setChoix] = useState<Record<string, string>>({});
  const [apres, setApres] = useState("eteindre");
  const [saisie, setSaisie] = useState("");
  // Même raison que pour le test : remise à zéro à chaque ouverture.
  useEffect(() => {
    if (ouvert) { setOperation("effacer"); setChoix({}); setApres("eteindre"); setSaisie(""); }
  }, [ouvert]);
  const disques = Object.keys(choix);
  const nombre = `${disques.length} disque${disques.length > 1 ? "s" : ""}`;
  const mot = operation === "effacer" ? "EFFACER" : "DETRUIRE";
  const parDefaut = Object.keys(METHODES[operation])[0]!;
  const changer = (o: keyof typeof METHODES) => {
    setOperation(o);
    setChoix((c) => Object.fromEntries(Object.keys(c).map((id) => [id, Object.keys(METHODES[o])[0]!])));
    setSaisie("");
  };
  const cocher = (id: string, coche: boolean) =>
    setChoix((c) => {
      const { [id]: _ancien, ...reste } = c;
      return coche ? { ...reste, [id]: parDefaut } : reste;
    });
  return (
    <Confirmation
      ouvert={ouvert} fermer={fermer} danger bloque={disques.length === 0 || saisie !== mot} titre={`Effacer des disques ${de(nomAppareil(appareil))}`}
      texte="TWT Deploy redémarre l’appareil dès qu’il le peut, et les fichiers des disques choisis sont perdus pour de bon. S’il ne redémarre pas, faites-le à la main."
      action={disques.length === 0 ? "Effacer" : operation === "effacer" ? `Effacer ${nombre}` : `Tester et effacer ${nombre}`}
      surAction={() => {
        const libelles: Record<string, string> = METHODES[operation];
        const detail = Object.fromEntries(Object.entries(choix).map(([id, m]) => [id, libelles[m]!]));
        if (operation === "effacer") {
          effacer(appareil.id, detail, apres, `Effacement de ${nombre}`);
          annoncer("Effacement demandé", `${nomAppareil(appareil)}. Il ne s’annule pas.`);
        } else {
          tester(appareil.id, detail, apres, `Test en écriture de ${nombre}`, true);
          annoncer("Test en écriture demandé", nomAppareil(appareil));
        }
        aller(`/appareils/${appareil.id}/operation`);
      }}
    >
      <div className="flex flex-col gap-5">
        <Radio.Group legend="Que faire ?" value={operation} onValueChange={(v) => changer(v as keyof typeof METHODES)}>
          <Radio.Item value="effacer" label="Effacer. Cela ne s’annule pas." />
          <Radio.Item value="ecrire" label="Tester en écrivant. Les données sont détruites aussi." />
        </Radio.Group>
        <fieldset className="m-0 flex min-w-0 flex-col gap-2.5 border-0 p-0">
          <legend className="mb-2.5 p-0 text-base font-medium text-kumo-default">Disques concernés</legend>
          {appareil.disques.map((d) => {
            const methode = choix[d.id];
            return (
              <div key={d.id} className={cn("rounded-lg p-3 ring", methode ? "ring-kumo-contrast" : "ring-kumo-hairline")}>
                <Checkbox label={`${d.taille}, ${d.type}`} checked={Boolean(methode)} onCheckedChange={(v) => cocher(d.id, v)} />
                <p className="mt-1 mb-0 text-sm text-pretty text-kumo-subtle">{d.modele} ({d.chemin}). {d.contenu ? `Contient : ${d.contenu}.` : "Aucun fichier détecté."}</p>
                {methode && <Select aria-label={`Méthode pour ${d.chemin}`} size="sm" className="mt-2 w-full" value={methode} onValueChange={(v) => setChoix((c) => ({ ...c, [d.id]: String(v) }))} items={METHODES[operation]} />}
              </div>
            );
          })}
        </fieldset>
        <Select label="Quand c’est fini" className="w-full" value={apres} onValueChange={(v) => setApres(String(v))} items={{ eteindre: "Éteindre l’appareil", redemarrer: "Le redémarrer" }} />
        <Input label={`Saisissez ${mot} pour confirmer`} value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
      </div>
    </Confirmation>
  );
}
