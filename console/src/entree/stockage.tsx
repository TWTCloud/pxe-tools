/** Le dossier du serveur où déposer les fichiers ISO : le choisir, ou en créer un. */
import { Button, Input, LayerDialog, Loader } from "@cloudflare/kumo";
import { ArrowElbowLeftUpIcon, FolderIcon, FolderPlusIcon } from "@phosphor-icons/react";
import { useMemo, useRef, useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { creerGarde } from "../envoi.ts";
import { creerDossier, lireDossier } from "./serveur.ts";

const RANG = "flex min-h-11 w-full items-center gap-3 px-3 py-2 text-left text-base";
const CLIC = "cursor-pointer hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset";

export function FenetreStockage({ fermer, dossier, choisir }: { fermer: () => void; dossier: { directory: string; inbox: string }; choisir: (dossier: string) => Promise<unknown> }) {
  const [garde] = useState(creerGarde);
  const [ici, setIci] = useState(dossier.directory);
  const [nom, setNom] = useState<string>();
  const [attente, setAttente] = useState<"creation" | "choix">();
  const [echec, setEchec] = useState<string>();
  const titre = useRef<HTMLParagraphElement>(null);

  const lire = useMemo(() => () => lireDossier(ici), [ici]);
  const { donnees, erreur } = useLecture(lire);
  // Pendant la lecture, la réponse précédente décrit encore un autre dossier.
  const contenu = donnees && (donnees.path ?? "") === ici ? donnees : undefined;

  const ouvrir = (chemin: string) => {
    setIci(chemin);
    setNom(undefined);
    setEchec(undefined);
    titre.current?.focus();
  };
  const lancer = (genre: "creation" | "choix", action: () => Promise<unknown>) => {
    const reponse = garde(action);
    if (!reponse) return;
    setAttente(genre);
    setEchec(undefined);
    reponse.then(() => setAttente(undefined), (raison: Error) => {
      setAttente(undefined);
      setEchec(raison.message);
    });
  };
  const nomRefuse = nom !== undefined && nom !== "" && (nom.length > 128 || /[/\\]/.test(nom) || nom.startsWith("."));
  const creer = () => {
    if (nom && !nomRefuse) lancer("creation", () => creerDossier(ici, nom.trim()).then(ouvrir));
  };
  const retenir = (directory: string) => lancer("choix", () => choisir(directory).then(fermer));

  return (
    <LayerDialog.Root open onOpenChange={(ouvert) => !ouvert && !attente && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Changer le dossier d’import</LayerDialog.Title>
        <LayerDialog.Description>TWT Deploy y crée un sous-dossier « inbox » pour vos fichiers. Les copies de travail et les ISO gardées vont à côté.</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-4">
            <p ref={titre} tabIndex={-1} aria-live="polite" className="m-0 text-base font-medium break-all outline-none">{ici ? <span className="donnee whitespace-normal">{ici}</span> : "Emplacements de stockage du serveur"}</p>
            <ul aria-label="Dossiers" className="m-0 list-none overflow-hidden rounded-lg p-0 ring ring-kumo-hairline">
              {ici && <li><button type="button" disabled={attente !== undefined} onClick={() => ouvrir(contenu?.parent ?? "")} className={`${RANG} ${CLIC} text-kumo-subtle`}><ArrowElbowLeftUpIcon size={16} />Dossier précédent</button></li>}
              {contenu?.directories.map((d) => (
                <li key={d.path} className="border-t border-kumo-hairline first:border-t-0">
                  {d.unavailable ? (
                    <div className={`${RANG} text-kumo-subtle`}>
                      <FolderIcon size={16} className="shrink-0" />
                      <span className="min-w-0"><span className="block break-all">{d.name}</span><span className="block text-sm text-pretty">{d.unavailable}</span></span>
                    </div>
                  ) : (
                    <button type="button" disabled={attente !== undefined} onClick={() => ouvrir(d.path)} className={`${RANG} ${CLIC}`}>
                      <FolderIcon size={16} weight="fill" className="shrink-0 text-kumo-subtle" />
                      <span className="min-w-0"><span className="block break-all">{d.name}</span>{d.note && <span className="block text-sm text-pretty text-kumo-subtle">{d.note}</span>}</span>
                    </button>
                  )}
                </li>
              ))}
              {contenu?.directories.length === 0 && <li className="border-t border-kumo-hairline px-3 py-3 text-sm text-kumo-subtle first:border-t-0">{ici ? "Aucun sous-dossier." : "Aucun emplacement de stockage."}</li>}
              {!contenu && !erreur && <li className="flex justify-center border-t border-kumo-hairline py-4 first:border-t-0"><Loader size={16} aria-label="Lecture du dossier" /></li>}
              {!contenu && erreur && <li className="border-t border-kumo-hairline px-3 py-3 text-sm text-kumo-subtle first:border-t-0">Impossible d’ouvrir ce dossier.</li>}
            </ul>
            {contenu?.truncated && <p className="m-0 text-sm text-kumo-subtle">Seuls les 256 premiers dossiers sont affichés.</p>}
            {contenu?.can_create && (nom === undefined ? (
              <Button size="sm" variant="secondary" icon={FolderPlusIcon} className="self-start" onClick={() => setNom("")}>Créer un dossier ici</Button>
            ) : (
              <div className="flex items-start gap-2">
                <div className="min-w-0 flex-1">
                  <Input label="Nom du nouveau dossier" autoFocus value={nom} onChange={(e) => setNom(e.target.value.trimStart())} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); creer(); } }} spellCheck={false} autoComplete="off"
                    {...(nomRefuse ? { error: "Sans barre oblique, et sans point au début.", "aria-invalid": true } : {})} />
                </div>
                <Button variant="secondary" className="mt-6.5" loading={attente === "creation"} disabled={!nom || nomRefuse} onClick={creer}>Créer</Button>
              </div>
            ))}
            <p className="m-0 text-sm text-pretty text-kumo-subtle">
              {!ici ? <>Aujourd’hui : <span className="donnee break-all whitespace-normal">{dossier.inbox}</span></>
                : contenu?.selectable ? "Les nouvelles préparations utiliseront ce dossier. Les fichiers déjà en place n’y sont pas déplacés."
                : contenu?.can_create ? "Ce dossier n’est pas prévu pour TWT Deploy. Choisissez un sous-dossier, ou créez-en un."
                : contenu?.selection_reason}
            </p>
            {echec && <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{echec}</p>}
            {dossier.directory && <Button size="sm" variant="ghost" className="-ml-2 self-start" disabled={attente !== undefined} onClick={() => retenir("")}>Revenir au dossier d’origine</Button>}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action disabled={!contenu?.selectable || attente !== undefined} onClick={() => retenir(ici)}>Choisir ce dossier</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
