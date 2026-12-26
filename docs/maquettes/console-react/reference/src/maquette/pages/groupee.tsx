import { Banner, Checkbox, Input, LayerDialog, LinkButton, Select, Switch } from "@cloudflare/kumo";
import { CheckCircleIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { serieImage, type Appareil, type Modele } from "../donnees.ts";
import { nomAppareil, programmer, useMaquette } from "../magasin.ts";
import { lien } from "../route.ts";

/** Ce que le moteur vérifie avant une installation par lots : un modèle Debian, un nom, un disque sans ambiguïté. */
function refus(a: Appareil, modele: Modele | undefined): string | null {
  if (a.secours) return "Quittez d’abord son mode récupération.";
  if (a.etat === "inconnu") return "Indiquez d’abord comment sa dernière installation s’est terminée.";
  if (!["pret", "installe"].includes(a.etat)) return a.etat === "echec" || a.etat === "aInventorier" ? "Refaites d’abord son inventaire." : "Une opération est déjà prévue ou en cours.";
  if (!a.nom) return "Cet appareil n’a pas encore de nom. Installez-le seul.";
  if (a.disques.length > 1 && !modele?.surMesure) return "Plusieurs disques : il faut un modèle qui les partitionne lui-même. Sinon, installez-le seul.";
  if (modele?.surMesure && a.disques.length < modele.surMesure.disques) return `Le modèle demande ${modele.surMesure.disques} disques. Sélectionnez le disque dans l’assistant individuel.`;
  return null;
}

/** Ce qui sera fait à cet appareil, en une phrase. */
function effet(a: Appareil, modele: Modele | undefined): string {
  const plan = modele?.surMesure;
  if (plan) return `${plan.disques} disques seront ${plan.preEffacement ? "effacés au préalable, puis réinstallés" : "réinstallés"}. ${plan.reseau.join(". ")}.`;
  const d = a.disques[0];
  return `Le disque de ${d?.taille} (${d?.modele}) sera effacé. ${d?.contenu ? `Il contient ${d.contenu}.` : "Aucun fichier détecté."}`;
}

export function InstallationGroupee({ ouvert, fermer, appareils, terminer }: { ouvert: boolean; fermer: () => void; appareils: Appareil[]; terminer: () => void }) {
  const { modeles, images, installations } = useMaquette();
  const debian = modeles.filter((m) => m.famille === "debian");
  const [modele, setModele] = useState(debian[0]?.id ?? "");
  const [accord, setAccord] = useState(false);
  const [saisie, setSaisie] = useState("");
  const [redemarrer, setRedemarrer] = useState(false);
  const [verifie, setVerifie] = useState(false);
  // Les appareils sortent de la sélection une fois programmés : le résultat garde les siens.
  const [resultat, setResultat] = useState<{ faits: Appareil[]; ecartes: { a: Appareil; motif: string }[] } | null>(null);
  // La fenêtre reste montée pour son animation de fermeture : le formulaire repart de zéro à chaque ouverture.
  useEffect(() => {
    if (ouvert) { setAccord(false); setSaisie(""); setRedemarrer(false); setVerifie(false); setResultat(null); }
  }, [ouvert]);

  const choisi = debian.find((m) => m.id === modele);
  const possibles = appareils.filter((a) => !refus(a, choisi));
  // Comme le moteur : l’image prête de la série du modèle, choisie pour le processeur de chaque appareil.
  const image = images.find((i) => i.etat === "prete" && i.architecture === "Intel / AMD 64 bits" && serieImage(i) === choisi?.version);
  const preEffacement = choisi?.surMesure?.preEffacement ?? false;
  const memeAdresse = possibles.length > 1 && (choisi?.surMesure?.reseau.some((l) => l.includes("adresse fixe")) ?? false);
  const bloque = possibles.length === 0 || !image || memeAdresse;

  const reinitialiser = () => { setVerifie(false); setAccord(false); setSaisie(""); };

  const programmerTout = () => {
    if (!image || !choisi) return;
    possibles.forEach((a) => programmer(a.id, { imageId: image.id, modeleId: choisi.id, disqueId: a.disques[0]?.id ?? "", nom: a.nom ?? a.id, reseau: "Selon le modèle", compte: choisi.compte }));
    setResultat({ faits: possibles, ecartes: appareils.filter((a) => !possibles.includes(a)).map((a) => ({ a, motif: refus(a, choisi) ?? "" })) });
    terminer();
  };

  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer" size="lg">
        <LayerDialog.Title>{!resultat ? "Installer plusieurs appareils" : resultat.faits.length > 1 ? `${resultat.faits.length} installations programmées` : "1 installation programmée"}</LayerDialog.Title>
        <LayerDialog.Description>
          {!resultat ? "Les appareils reçoivent tous Debian avec le même modèle d’installation. Pour un autre système, installez-les un par un."
            : redemarrer ? "Les redémarrages sont demandés. Un appareil qui ne réagit pas est à redémarrer à la main." : "Elles commenceront au démarrage de chaque appareil par le réseau."}
        </LayerDialog.Description>
        <LayerDialog.Body>
          {resultat ? (
            <ul className="m-0 list-none rounded-lg p-0 ring ring-kumo-hairline">
              {resultat.faits.map((a) => (
                <li key={a.id} className="flex flex-wrap items-center justify-between gap-3 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                  <span className="flex items-center gap-3 text-base font-medium"><CheckCircleIcon size={18} className="shrink-0 text-kumo-success" />{nomAppareil(a)}</span>
                  {installations[a.id] && <LinkButton href={lien(`/appareils/${a.id}/suivi`)} size="sm" variant="secondary" onClick={fermer}>Suivre l’installation</LinkButton>}
                </li>
              ))}
              {resultat.ecartes.map(({ a, motif }) => (
                <li key={a.id} className="flex items-start gap-3 border-t border-kumo-hairline px-4 py-3">
                  <ProhibitIcon size={18} className="mt-0.5 shrink-0 text-kumo-subtle" />
                  <span className="min-w-0"><span className="block text-base font-medium">{nomAppareil(a)}</span><span className="block text-sm text-pretty text-kumo-subtle">Non programmée. {motif}</span></span>
                </li>
              ))}
            </ul>
          ) : (
            <div className="flex flex-col gap-5">
              <Select label="Modèle d’installation" value={modele} onValueChange={(v) => { setModele(String(v)); reinitialiser(); }} items={Object.fromEntries(debian.map((m) => [m.id, `${m.nom} (${m.version})`]))} className="w-full" />
              <ul className="m-0 list-none rounded-lg p-0 ring ring-kumo-hairline">
                {appareils.map((a) => {
                  const motif = refus(a, choisi);
                  return (
                    <li key={a.id} className="flex items-start gap-3 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                      {motif ? <ProhibitIcon size={18} className="mt-0.5 shrink-0 text-kumo-subtle" /> : <CheckCircleIcon size={18} className="mt-0.5 shrink-0 text-kumo-success" />}
                      <span className="min-w-0">
                        <span className="block text-base font-medium">{nomAppareil(a)}</span>
                        <span className="block text-sm text-pretty text-kumo-subtle">{motif ?? effet(a, choisi)}</span>
                      </span>
                    </li>
                  );
                })}
              </ul>
              <p className="m-0 text-sm text-pretty text-kumo-subtle">L’image {choisi?.version ?? "Debian"} est choisie pour chaque appareil selon son processeur.</p>
              {/* Le choix du redémarrage fait partie de ce qui est vérifié : le changer demande une nouvelle vérification. */}
              <Switch label="Demander le redémarrage de ces appareils" checked={redemarrer} onCheckedChange={(v) => { setRedemarrer(v); reinitialiser(); }} />
              {!image && <Banner size="sm" variant="error" title={`Aucune image ${choisi?.version ?? "Debian"} prête. Ajoutez-en une, ou choisissez un autre modèle.`} />}
              {memeAdresse && <Banner size="sm" variant="error" title="Le modèle attribuerait la même adresse fixe à plusieurs appareils. Choisissez un autre modèle, ou installez-les un par un." />}
              {verifie && (
                <>
                  <Banner size="sm" title="Vérification réussie : l’image est prête et le serveur accepte ces installations." />
                  <Checkbox checked={accord} onCheckedChange={(v) => setAccord(Boolean(v))} label={possibles.length > 1 ? `J’accepte que les disques de ces ${possibles.length} appareils soient effacés` : choisi?.surMesure ? "J’accepte que les disques de cet appareil soient effacés" : "J’accepte que le disque de cet appareil soit effacé"} />
                  {preEffacement && <Input label="Saisissez EFFACER pour confirmer l’effacement préalable" value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />}
                </>
              )}
            </div>
          )}
        </LayerDialog.Body>
        {!resultat && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action
              variant={verifie ? "destructive" : "primary"}
              disabled={bloque || (verifie && (!accord || (preEffacement && saisie !== "EFFACER")))}
              onClick={() => (verifie ? programmerTout() : setVerifie(true))}
            >
              {possibles.length === 0 ? "Aucun appareil prêt" : !verifie ? "Vérifier avant d’installer" : `Effacer et installer ${possibles.length} ${possibles.length > 1 ? "appareils" : "appareil"}`}
            </LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
