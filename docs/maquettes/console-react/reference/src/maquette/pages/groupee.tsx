import { Banner, Checkbox, LayerDialog, Select, Switch } from "@cloudflare/kumo";
import { CheckCircleIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { serieImage, type Appareil } from "../donnees.ts";
import { annoncer, nomAppareil, programmer, useMaquette } from "../magasin.ts";

/** Ce que le moteur vérifie avant une installation par lots : un modèle Debian, un nom, un disque sans ambiguïté. */
function refus(a: Appareil): string | null {
  if (a.secours) return "Quittez d’abord son mode récupération.";
  if (a.etat === "inconnu") return "Indiquez d’abord comment sa dernière installation s’est terminée.";
  if (!["pret", "installe"].includes(a.etat)) return a.etat === "echec" || a.etat === "aInventorier" ? "Refaites d’abord son inventaire." : "Une opération est déjà prévue ou en cours.";
  if (!a.nom) return "Cet appareil n’a pas encore de nom. Installez-le seul.";
  if (a.disques.length > 1) return "Plusieurs disques : il faut un modèle qui les partitionne lui-même. Sinon, installez-le seul.";
  return null;
}

export function InstallationGroupee({ ouvert, fermer, appareils, terminer }: { ouvert: boolean; fermer: () => void; appareils: Appareil[]; terminer: () => void }) {
  const { modeles, images } = useMaquette();
  const debian = modeles.filter((m) => m.famille === "debian");
  const [modele, setModele] = useState(debian[0]?.id ?? "");
  const [accord, setAccord] = useState(false);
  const [redemarrer, setRedemarrer] = useState(false);
  const [verifie, setVerifie] = useState(false);
  // La fenêtre reste montée pour son animation de fermeture : le formulaire repart de zéro à chaque ouverture.
  useEffect(() => {
    if (ouvert) { setAccord(false); setRedemarrer(false); setVerifie(false); }
  }, [ouvert]);

  const possibles = appareils.filter((a) => !refus(a));
  const choisi = debian.find((m) => m.id === modele);
  // Comme le moteur : l’image prête de la série du modèle.
  const image = images.find((i) => i.etat === "prete" && i.architecture === "Intel / AMD 64 bits" && serieImage(i) === choisi?.version);

  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer" size="lg">
        <LayerDialog.Title>Installer plusieurs appareils</LayerDialog.Title>
        <LayerDialog.Description>Les appareils reçoivent tous Debian avec le même modèle d’installation. Pour un autre système, installez-les un par un.</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-5">
            <Select label="Modèle d’installation" value={modele} onValueChange={(v) => { setModele(String(v)); setVerifie(false); setAccord(false); }} items={Object.fromEntries(debian.map((m) => [m.id, `${m.nom} (${m.version})`]))} className="w-full" />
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
            {/* Le choix du redémarrage fait partie de ce qui est vérifié : le changer demande une nouvelle vérification. */}
            <Switch label="Demander le redémarrage de ces appareils" checked={redemarrer} onCheckedChange={(v) => { setRedemarrer(v); setVerifie(false); setAccord(false); }} />
            {!image && <Banner size="sm" variant="error" title={`Aucune image ${choisi?.version ?? "Debian"} prête. Ajoutez-en une, ou choisissez un autre modèle.`} />}
            {verifie && (
              <>
                <Banner size="sm" title="Vérification réussie : l’image est prête et le serveur accepte ces installations." />
                <Checkbox checked={accord} onCheckedChange={(v) => setAccord(Boolean(v))} label={possibles.length > 1 ? `J’accepte que les disques de ces ${possibles.length} appareils soient effacés` : `J’accepte que le disque de ${nomAppareil(possibles[0] as Appareil)} soit effacé`} />
              </>
            )}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action
            variant={verifie ? "destructive" : "primary"}
            disabled={possibles.length === 0 || !image || (verifie && !accord)}
            onClick={() => {
              if (!verifie) { setVerifie(true); return; }
              if (!image || !choisi) return;
              possibles.forEach((a) => programmer(a.id, { imageId: image.id, modeleId: choisi.id, disqueId: a.disques[0]?.id ?? "", nom: a.nom ?? a.id, reseau: "Selon le modèle", compte: choisi.compte }));
              annoncer(possibles.length > 1 ? `${possibles.length} installations programmées` : "Installation programmée", redemarrer ? "Les redémarrages sont demandés. Un appareil qui ne réagit pas est à redémarrer à la main." : "Elles commenceront au démarrage de chaque appareil par le réseau.");
              terminer();
              fermer();
            }}
          >
            {possibles.length === 0 ? "Aucun appareil prêt" : !verifie ? "Vérifier avant d’installer" : `Effacer et installer ${possibles.length} ${possibles.length > 1 ? "appareils" : "appareil"}`}
          </LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
