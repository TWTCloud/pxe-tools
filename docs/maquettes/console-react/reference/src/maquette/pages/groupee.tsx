import { Checkbox, LayerDialog, Select, Switch } from "@cloudflare/kumo";
import { CheckCircleIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import type { Appareil } from "../donnees.ts";
import { annoncer, nomAppareil, programmer, trouverImage, useMaquette } from "../magasin.ts";

/** Ce que le moteur vérifie avant une installation par lots : un modèle Debian, un nom, un disque sans ambiguïté. */
function refus(a: Appareil): string | null {
  if (a.etat === "inconnu") return "Indiquez d’abord comment sa dernière installation s’est terminée.";
  if (!["pret", "installe"].includes(a.etat)) return a.etat === "echec" ? "Refaites d’abord son inventaire." : "Une opération est déjà prévue ou en cours.";
  if (!a.nom) return "Cet appareil n’a pas encore de nom. Installez-le seul.";
  if (a.disques.length > 1) return "Plusieurs disques : installez-le seul pour choisir le bon.";
  return null;
}

export function InstallationGroupee({ ouvert, fermer, appareils, terminer }: { ouvert: boolean; fermer: () => void; appareils: Appareil[]; terminer: () => void }) {
  const { modeles } = useMaquette();
  const debian = modeles.filter((m) => m.famille === "debian");
  const [modele, setModele] = useState(debian[0]?.id ?? "");
  const [accord, setAccord] = useState(false);
  const [redemarrer, setRedemarrer] = useState(true);
  useEffect(() => {
    if (ouvert) setAccord(false);
  }, [ouvert]);

  const possibles = appareils.filter((a) => !refus(a));
  const image = trouverImage("debian-13");

  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer" size="lg">
        <LayerDialog.Title>Installer plusieurs appareils</LayerDialog.Title>
        <LayerDialog.Description>Les appareils reçoivent tous Debian avec le même modèle d’installation. Pour un autre système, installez-les un par un.</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-5">
            <Select label="Modèle d’installation" value={modele} onValueChange={(v) => setModele(String(v))} items={Object.fromEntries(debian.map((m) => [m.id, `${m.nom} (${m.version})`]))} className="w-full" />
            <ul className="m-0 list-none rounded-lg p-0 ring ring-kumo-hairline">
              {appareils.map((a) => {
                const motif = refus(a);
                const d = a.disques[0];
                return (
                  <li key={a.id} className="flex items-start gap-3 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                    {motif ? <ProhibitIcon size={18} className="mt-0.5 shrink-0 text-kumo-subtle" /> : <CheckCircleIcon size={18} className="mt-0.5 shrink-0 text-kumo-success" />}
                    <span className="min-w-0">
                      <span className="block text-base font-medium">{nomAppareil(a)}</span>
                      <span className="block text-sm text-pretty text-kumo-subtle">
                        {motif ?? `Le disque de ${d?.taille} (${d?.modele}) sera effacé. ${d?.contenu ? `Il contient ${d.contenu}.` : "Aucun fichier détecté."}`}
                      </span>
                    </span>
                  </li>
                );
              })}
            </ul>
            {possibles.length > 0 && (
              <>
                <Switch label="Redémarrer ces appareils maintenant" checked={redemarrer} onCheckedChange={setRedemarrer} />
                <Checkbox checked={accord} onCheckedChange={(v) => setAccord(Boolean(v))} label={possibles.length > 1 ? `J’accepte que les disques de ces ${possibles.length} appareils soient effacés` : `J’accepte que le disque de ${nomAppareil(possibles[0] as Appareil)} soit effacé`} />
              </>
            )}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action
            variant="destructive"
            disabled={!accord || possibles.length === 0}
            onClick={() => {
              possibles.forEach((a) => programmer(a.id, { imageId: image?.id ?? "debian-13", modeleId: modele, disqueId: a.disques[0]?.id ?? "", nom: a.nom ?? a.id, reseau: "Selon le modèle", compte: "atelier" }));
              annoncer(possibles.length > 1 ? `${possibles.length} installations programmées` : "Installation programmée", "Elles commenceront au démarrage de chaque appareil par le réseau.");
              terminer();
              fermer();
            }}
          >
            {possibles.length === 0 ? "Aucun appareil prêt" : `Effacer et installer ${possibles.length} ${possibles.length > 1 ? "appareils" : "appareil"}`}
          </LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
