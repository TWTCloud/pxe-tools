/** Toutes les actions qui touchent un appareil : une confirmation, un effet annoncé, un retour. */
import { Input, Radio } from "@cloudflare/kumo";
import { useEffect, useState } from "react";
import { Confirmation } from "../composants.tsx";
import type { Appareil } from "../donnees.ts";
import { de, annoncer, demander, nomAppareil, refaireInventaire, supprimerAppareils } from "../magasin.ts";
import { aller } from "../route.ts";

export type NomAction = "redemarrer" | "arreter" | "inventaire" | "secours" | "quitter-secours" | "supprimer" | "effacer" | "tester";

export interface DemandeAction {
  nom: NomAction;
  appareils: Appareil[];
}

export function FenetreAction({ demande, fermer }: { demande: DemandeAction | null; fermer: () => void }) {
  const [derniere, setDerniere] = useState<DemandeAction | null>(demande);
  const [saisie, setSaisie] = useState("");
  const [test, setTest] = useState("court");
  useEffect(() => {
    if (demande) {
      setDerniere(demande);
      setSaisie("");
      setTest("court");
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
        <Confirmation {...commun} titre={`Redémarrer ${nom} ?`} texte="Les programmes en cours sur l’appareil seront fermés. Ses disques ne sont pas modifiés." action="Redémarrer"
          surAction={() => { demander(appareil.id, { libelle: "Redémarrage demandé", explication: "L’appareil redémarrera dès qu’il recevra l’instruction." }); annoncer("Redémarrage demandé", nom); }} />
      );
    case "arreter":
      return (
        <Confirmation {...commun} titre={`Arrêter ${nom} ?`} texte="L’appareil restera éteint jusqu’à ce que quelqu’un le rallume. Ses disques ne sont pas modifiés." action="Arrêter" danger
          surAction={() => { demander(appareil.id, { libelle: "Arrêt demandé", explication: "L’appareil s’éteindra dès qu’il recevra l’instruction." }); annoncer("Arrêt demandé", nom); }} />
      );
    case "inventaire":
      return (
        <Confirmation {...commun} titre={`Refaire l’inventaire ${de(nom)} ?`} texte="L’appareil redémarre par le réseau et PXE Tools relit son matériel. Comptez deux minutes. Ses disques ne sont pas modifiés." action="Refaire l’inventaire"
          surAction={() => { refaireInventaire(appareil.id); annoncer("Inventaire demandé", nom, "info"); }} />
      );
    case "secours":
      return (
        <Confirmation {...commun} titre={`Démarrer ${nom} en mode récupération ?`} texte="L’appareil démarre un petit système de secours, sans toucher à ses disques. Il y reviendra à chaque démarrage, jusqu’à ce que vous quittiez ce mode." action="Démarrer en récupération"
          surAction={() => { demander(appareil.id, { libelle: "Mode récupération", explication: "L’appareil démarre sur le système de secours à chaque allumage." }); annoncer("Mode récupération demandé", nom); }} />
      );
    case "quitter-secours":
      return (
        <Confirmation {...commun} titre="Quitter le mode récupération ?" texte="L’appareil redémarre et retrouve son système habituel." action="Quitter ce mode"
          surAction={() => { demander(appareil.id, null); annoncer("L’appareil redémarre sur son disque", nom); }} />
      );
    case "tester":
      return (
        <Confirmation {...commun} titre={`Tester les disques ${de(nom)}`} texte="L’appareil redémarre par le réseau et reste indisponible pendant le test. Ces tests lisent les disques, ils n’effacent rien." action="Lancer le test"
          surAction={() => { demander(appareil.id, { libelle: "Test de disque demandé", explication: "Le test commencera au prochain démarrage par le réseau." }); annoncer("Test demandé", nom); }}>
          <Radio.Group legend="Durée du test" value={test} onValueChange={(v) => setTest(String(v))}>
            <Radio.Item value="court" label="Court, environ 2 minutes" />
            <Radio.Item value="long" label="Long, plusieurs heures sur un grand disque" />
            <Radio.Item value="surface" label="Lecture complète de la surface" />
          </Radio.Group>
        </Confirmation>
      );
    case "effacer":
      return <Effacement {...commun} appareil={appareil} />;
    case "supprimer": {
      const plusieurs = active.appareils.length > 1;
      return (
        <Confirmation {...commun} danger bloque={saisie !== "SUPPRIMER"} action="Supprimer"
          titre={plusieurs ? `Supprimer ${active.appareils.length} appareils ?` : `Supprimer ${nom} ?`}
          texte="PXE Tools oublie l’appareil et son historique. L’ordinateur lui-même n’est pas modifié ; il réapparaîtra s’il démarre à nouveau par le réseau."
          surAction={() => {
            supprimerAppareils(active.appareils.map((a) => a.id));
            aller("/appareils");
            annoncer(plusieurs ? "Appareils supprimés" : "Appareil supprimé", plusieurs ? `${active.appareils.length} fiches retirées.` : nom);
          }}>
          {plusieurs && <p className="mt-0 mb-4 text-base text-kumo-default">{active.appareils.map(nomAppareil).join(", ")}</p>}
          <Input label="Saisissez SUPPRIMER pour confirmer" value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
        </Confirmation>
      );
    }
  }
}

function Effacement({ ouvert, fermer, appareil }: { ouvert: boolean; fermer: () => void; appareil: Appareil }) {
  const [disque, setDisque] = useState("");
  const [mode, setMode] = useState("partiel");
  const [saisie, setSaisie] = useState("");
  useEffect(() => {
    if (ouvert) { setDisque(""); setMode("partiel"); setSaisie(""); }
  }, [ouvert]);
  const cible = appareil.disques.find((d) => d.id === disque);
  return (
    <Confirmation
      ouvert={ouvert} fermer={fermer} danger bloque={!cible || saisie !== "EFFACER"} titre={`Effacer un disque ${de(nomAppareil(appareil))}`}
      texte="Les fichiers du disque choisi seront perdus pour de bon. L’effacement commence au prochain démarrage par le réseau." action={cible ? `Effacer le disque de ${cible.taille}` : "Effacer le disque"}
      surAction={() => {
        demander(appareil.id, { libelle: `Effacement du disque de ${cible?.taille} demandé`, explication: "Il commencera au prochain démarrage par le réseau. Vous pouvez encore l’annuler." });
        annoncer("Effacement programmé", `${nomAppareil(appareil)}, ${cible?.modele}`);
      }}
    >
      <div className="flex flex-col gap-5">
        <Radio.Group legend="Disque à effacer" appearance="card" value={disque} onValueChange={(v) => setDisque(String(v))}>
          {appareil.disques.map((d) => (
            <Radio.Item key={d.id} value={d.id} label={`${d.taille}, ${d.type}`} description={`${d.modele} (${d.chemin}). ${d.contenu ? `Contient : ${d.contenu}.` : "Aucun fichier détecté."}`} />
          ))}
        </Radio.Group>
        <Radio.Group legend="Méthode" value={mode} onValueChange={(v) => setMode(String(v))}>
          <Radio.Item value="partiel" label="Rapide : début et fin du disque" />
          <Radio.Item value="complet" label="Complète : tout le disque, plusieurs heures" />
        </Radio.Group>
        <Input label="Saisissez EFFACER pour confirmer" value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
      </div>
    </Confirmation>
  );
}
