import { Button, ClipboardText, Collapsible, DropdownMenu, LinkButton, Loader, cn } from "@cloudflare/kumo";
import { ArrowClockwiseIcon, CaretRightIcon, CheckIcon, DotsThreeIcon, DownloadSimpleIcon, FlaskIcon, XCircleIcon, XIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { TOUCHES_MARQUES } from "../aide.tsx";
import { Carte, Confirmation, Details, EnTete, LogoFamille, Page, Touche } from "../composants.tsx";
import { etapeEffacement, etapesDe, type Appareil, type Installation } from "../donnees.ts";
import { de, annoncer, annulerInstallation, cloturer, demarrerSimulation, echouer, nomAppareil, nomImage, refaireInventaire, trancher, trouverImage, useMaquette } from "../magasin.ts";
import { aller, lien } from "../route.ts";

export function ConfirmerAnnulation({ ouvert, fermer, surAction }: { ouvert: boolean; fermer: () => void; surAction: () => void }) {
  return (
    <Confirmation ouvert={ouvert} fermer={fermer} titre="Annuler cette installation ?" texte="Elle n’a pas commencé. Le disque reste tel quel, et l’appareil retrouve son état précédent." action="Annuler l’installation" retour="La garder" danger surAction={surAction} />
  );
}

export function Suivi({ appareil: a }: { appareil: Appareil }) {
  const { installations } = useMaquette();
  const installation = installations[a.id];
  const [fenetre, setFenetre] = useState<"annuler" | "cloturer" | null>(null);

  if (!installation)
    return (
      <Page>
        <EnTete titre="Aucune installation à suivre" texte={a.etat === "inventaire" ? "TWT Deploy relit le matériel de l’appareil. Il sera prêt à installer après son redémarrage et une à deux minutes de lecture." : `Aucune installation n’est prévue sur ${nomAppareil(a)}.`}
          actions={<>
            <LinkButton href={lien(`/appareils/${a.id}`)} variant="secondary">Voir la fiche</LinkButton>
            {a.etat === "pret" && <LinkButton href={lien(`/appareils/${a.id}/installer`)} variant="primary">Installer un système</LinkButton>}
          </>} />
      </Page>
    );

  const image = trouverImage(installation.imageId);
  const systeme = image ? nomImage(image) : "Système";
  const disque = a.disques.find((d) => d.id === installation.disqueId);

  return (
    <Page className="max-w-[1080px]">
      <EnTete
        titre={<span className="flex items-center gap-3">{image && <LogoFamille id={image.famille} taille={26} />}Installation {de(systeme)}</span>}
        texte={<>Sur <a href={lien(`/appareils/${a.id}`)} className="text-kumo-default underline decoration-kumo-line underline-offset-3 hover:decoration-current">{nomAppareil(a)}</a>, demandée {installation.demandee}.</>}
        actions={
          installation.phase === "attente" ? <Button variant="secondary" onClick={() => setFenetre("annuler")}>{installation.expire ? "Retirer l’affectation…" : "Annuler l’installation…"}</Button>
            : installation.phase === "encours" ? (
              <DropdownMenu>
                <DropdownMenu.Trigger render={<Button variant="secondary" shape="square" aria-label="Autres actions"><DotsThreeIcon size={18} weight="bold" /></Button>} />
                <DropdownMenu.Content className="min-w-64">
                  <DropdownMenu.Item icon={DownloadSimpleIcon} onClick={() => annoncer("Maquette", "Le journal serait téléchargé.", "info")}>Télécharger le journal</DropdownMenu.Item>
                  <DropdownMenu.Item icon={XIcon} onClick={() => setFenetre("cloturer")}>Clôturer le suivi…</DropdownMenu.Item>
                </DropdownMenu.Content>
              </DropdownMenu>
            ) : undefined
        }
      />

      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_320px]">
        <div className="double-bordure min-w-0">
          <div className="overflow-hidden rounded-[10px] bg-kumo-base ring ring-kumo-line">
            <Maintenant a={a} i={installation} systeme={systeme} />
            <Etapes i={installation} />
          </div>
        </div>
        <div className="flex min-w-0 flex-col gap-5">
          <Carte titre="Vos choix">
            <Details
              lignes={[
                { libelle: "Système", valeur: systeme },
                { libelle: "Disque", valeur: disque ? `${disque.taille}, ${disque.type}` : "Inconnu" },
                { libelle: "Nom", valeur: installation.nom || "À choisir sur l’appareil" },
                { libelle: "Compte", valeur: installation.compte || "À choisir sur l’appareil" },
                { libelle: "Réseau", valeur: installation.reseau },
              ]}
            />
          </Carte>
          <CommandesMaquette a={a} i={installation} />
        </div>
      </div>

      <ConfirmerAnnulation ouvert={fenetre === "annuler"} fermer={() => setFenetre(null)} surAction={() => { annulerInstallation(a.id); aller(`/appareils/${a.id}`); annoncer("Installation annulée", "Rien n’a été modifié sur l’appareil."); }} />
      <Confirmation ouvert={fenetre === "cloturer"} fermer={() => setFenetre(null)} titre="Clôturer le suivi ?" action="Clôturer le suivi" danger
        texte={<>TWT Deploy cessera d’attendre des nouvelles de l’appareil. <strong className="font-medium text-kumo-default">Cela n’arrête pas l’installation</strong> : elle peut continuer sur l’appareil, et son résultat sera enregistré s’il arrive. Allez d’abord voir son écran.</>}
        surAction={() => { cloturer(a.id); annoncer("Suivi clôturé", nomAppareil(a), "default"); }} />
    </Page>
  );
}

/** Après une clôture, seul quelqu’un devant l’appareil peut dire comment l’installation s’est terminée. */
export function ChoixApresCloture({ a, taille }: { a: Appareil; taille?: "sm" }) {
  const choisir = (etat: "installe" | "pret") => {
    trancher(a.id, etat);
    aller(`/appareils/${a.id}`);
    annoncer("État enregistré", etat === "installe" ? `${nomAppareil(a)} est noté installé.` : `${nomAppareil(a)} est prêt à installer.`);
  };
  return (
    <>
      <Button {...(taille ? { size: taille } : {})} variant="secondary" onClick={() => choisir("installe")}>Il est installé</Button>
      <Button {...(taille ? { size: taille } : {})} variant="secondary" onClick={() => choisir("pret")}>Il faut recommencer</Button>
    </>
  );
}

/* ------------------------------------------------------- Ce qui se passe maintenant */

function Bloc({ titre, children, actions, ton }: { titre: ReactNode; children: ReactNode; actions?: ReactNode; ton?: "echec" | "reussite" }) {
  return (
    <div className={cn("border-b border-kumo-hairline px-5 py-5 sm:px-6", ton === "echec" && "bg-kumo-danger-tint")} role="status">
      <h2 className="m-0 text-[19px] leading-7 font-semibold tracking-[-0.01em] text-kumo-default">{titre}</h2>
      <div className="mt-1 text-base text-pretty text-kumo-default">{children}</div>
      {actions && <div className="mt-4 flex flex-wrap gap-2">{actions}</div>}
    </div>
  );
}

function Maintenant({ a, i, systeme }: { a: Appareil; i: Installation; systeme: string }) {
  const nom = nomAppareil(a);
  const touche = TOUCHES_MARQUES.find((t) => t.marque === a.marque)?.touche;

  if (i.phase === "attente")
    return (
      <Bloc titre={`Démarrez ${nom} pour commencer`}>
        <p className="m-0">Allumez-le, ou redémarrez-le s’il est déjà allumé. L’installation part toute seule dès qu’il passe par le réseau.</p>
        {i.imageId.startsWith("windows") && <p className="mt-2 mb-0">{i.expire ? <>Windows lui est réservé jusqu’à <strong className="font-semibold">{i.expire}</strong>.</> : "Le démarrage et la copie doivent tenir dans l’heure."} Passé ce délai, il faudra reprogrammer. Programmer un autre Windows annule celle-ci.</p>}
        <p className="mt-2 mb-0 text-kumo-subtle">
          Il démarre sur son disque ? Redémarrez-le en appuyant plusieurs fois sur {touche ? <><Touche>{touche}</Touche> (appareils {a.marque})</> : "la touche du menu de démarrage"}, puis choisissez « Network Boot ».
        </p>
      </Bloc>
    );
  if (i.phase === "encours")
    return (
      <Bloc titre={`Étape ${i.etape + 1} sur ${etapesDe(i.imageId).length} : ${etapesDe(i.imageId)[i.etape]?.titre.toLowerCase()}`}>
        <p className="m-0">Laissez l’appareil allumé et branché. Vous pouvez quitter cette page : l’installation continue.</p>
        <p className="mt-1 mb-0 text-sm text-kumo-subtle">Dernier signal reçu {i.dernierSignal}. Cette page s’actualise seule.</p>
      </Bloc>
    );
  if (i.phase === "reussie")
    return (
      <Bloc ton="reussite" titre={<span className="flex items-center gap-2.5"><span className="inline-flex size-6 items-center justify-center rounded-full bg-kumo-success-tint text-kumo-success"><CheckIcon size={14} weight="bold" /></span>{nom} est prêt</span>}
        actions={<><LinkButton href={lien(`/appareils/${a.id}`)} variant="primary">Voir la fiche</LinkButton><LinkButton href={lien("/installer")} variant="secondary">Installer un autre appareil</LinkButton>{!i.imageId.startsWith("windows") && <Button variant="ghost" onClick={() => annoncer("Maquette", "Les journaux d’installation et de configuration seraient téléchargés.", "info")}><DownloadSimpleIcon size={16} />Journaux</Button>}</>}>
        <p className="m-0">{systeme} est installé. {i.imageId.startsWith("windows") ? (i.compte ? <>Ouvrez une session avec le compte « {i.compte} ».</> : <>Ouvrez une session avec le compte créé sur l’appareil.</>) : <>Connectez-vous avec le compte « {i.compte} » et le mot de passe {i.modeleId ? "du modèle" : "choisi"}.</>}</p>
        {i.imageId.startsWith("debian") && a.ip && (
          <div className="mt-3 max-w-sm">
            <ClipboardText text={`ssh ${i.compte}@${a.ip}`} labels={{ copyAction: "Copier la commande" }} tooltip={{ text: "Copier", copiedText: "Copié" }} />
            <p className="mt-1.5 mb-0 text-sm text-kumo-subtle">À saisir dans un terminal pour vous y connecter à distance.</p>
          </div>
        )}
      </Bloc>
    );
  if (i.phase === "echec") {
    const efface = i.etape >= etapeEffacement(i.imageId);
    return (
      <Bloc ton="echec" titre={<span className="flex items-center gap-2.5"><XCircleIcon size={24} weight="fill" className="shrink-0 text-kumo-danger" />{i.signalement?.message ?? "L’installation s’est arrêtée."}</span>}
        actions={<>
          <Button variant="primary" onClick={() => { refaireInventaire(a.id); aller(`/appareils/${a.id}`); annoncer("Inventaire demandé", "Si l’appareil ne redémarre pas, faites-le à la main.", "info"); }}><ArrowClockwiseIcon size={16} />Refaire l’inventaire</Button>
          <Button variant="secondary" onClick={() => annoncer("Maquette", "Le journal serait téléchargé.", "info")}><DownloadSimpleIcon size={16} />Télécharger le journal</Button>
        </>}>
        <p className="m-0">{i.signalement?.explication}</p>
        {efface && <p className="mt-2 mb-0">Le disque a déjà été effacé : l’appareil ne démarrera pas tant qu’un système n’est pas installé.</p>}
        <h3 className="mt-4 mb-1.5 text-base font-semibold">Que faire ?</h3>
        <ol className="m-0 flex list-decimal flex-col gap-1 pl-5">
          <li>Vérifiez que l’appareil est branché et que votre connexion Internet fonctionne.</li>
          <li>Refaites l’inventaire. Si l’appareil ne redémarre pas seul, redémarrez-le à la main.</li>
          <li>Relancez l’installation depuis sa fiche.</li>
        </ol>
      </Bloc>
    );
  }
  return (
    <Bloc titre="Suivi clôturé" actions={<><ChoixApresCloture a={a} /><LinkButton href={lien(`/appareils/${a.id}`)} variant="ghost">Voir la fiche</LinkButton></>}>
      <p className="m-0">TWT Deploy ne sait pas comment cette installation s’est terminée. Regardez l’écran {de(nom)}, puis indiquez ce que vous y voyez. Si l’appareil annonce lui-même la fin, elle sera enregistrée.</p>
    </Bloc>
  );
}

/* -------------------------------------------------------------------------- Étapes */

function Etapes({ i }: { i: Installation }) {
  const [journal, setJournal] = useState(false);
  const etapes = etapesDe(i.imageId);
  return (
    <>
      <ol aria-label="Étapes de l’installation" className="m-0 list-none px-5 py-5 sm:px-6">
        {etapes.map((e, n) => {
          const faite = n < i.etape || (i.phase === "reussie" && n <= i.etape);
          const active = n === i.etape && !faite;
          const echec = active && i.phase === "echec";
          const encours = active && i.phase === "encours";
          const premiere = i.phase === "attente" && n === 0;
          const muette = faite && i.muettes?.includes(n);
          const supposee = faite && i.supposees?.includes(n);
          const jamais = !faite && !active && (i.phase === "echec" || i.phase === "close");
          return (
            <li key={e.titre} aria-current={active ? "step" : undefined} className="relative flex gap-3.5 pb-4 last:pb-0">
              {n < etapes.length - 1 && <span aria-hidden="true" className={cn("absolute top-6 bottom-0 left-[11px] w-px", faite ? "bg-kumo-success/50" : "bg-kumo-line")} />}
              <span className={cn("relative inline-flex size-[23px] shrink-0 items-center justify-center rounded-full", faite && "bg-kumo-success-tint text-kumo-success", echec && "bg-kumo-danger text-white", encours && "bg-kumo-base text-kumo-default ring ring-kumo-line", !faite && !active && "bg-kumo-base ring ring-kumo-line")}>
                {faite ? <CheckIcon size={12} weight="bold" aria-label="Terminée" /> : echec ? <XIcon size={12} weight="bold" aria-label="En échec" /> : encours ? <Loader size={13} aria-label="En cours" /> : <span className={cn("size-1.5 rounded-full", premiere ? "bg-kumo-warning" : "bg-kumo-fill")} />}
              </span>
              <span className="min-w-0 flex-1">
                <span className={cn("block text-base leading-[23px]", active ? "font-semibold text-kumo-default" : faite ? "text-kumo-default" : "text-kumo-subtle")}>{e.titre}</span>
                {(active || premiere) && <span className="block text-sm text-pretty text-kumo-subtle">{echec ? "Arrêtée ici. Les étapes suivantes n’ont pas eu lieu." : e.aide}</span>}
              </span>
              <span className="chiffres shrink-0 text-right text-sm leading-[23px] text-kumo-subtle">{muette ? "Non signalée" : supposee ? `Supposée à ${i.heures[n]}` : faite ? i.heures[n] : premiere ? "En attente" : encours ? "En cours" : echec ? "Échec" : jamais ? "Non atteinte" : ""}</span>
            </li>
          );
        })}
      </ol>
      {i.heures.length > 0 && (
        <Collapsible.Root open={journal} onOpenChange={setJournal} className="border-t border-kumo-hairline">
          <Collapsible.Trigger render={<button type="button" className="flex h-11 w-full cursor-pointer items-center gap-2 px-5 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset sm:px-6"><CaretRightIcon size={12} className={cn("transition-transform duration-200", journal && "rotate-90")} />Messages reçus de l’appareil</button>} />
          <Collapsible.Panel>
            <ul className="m-0 flex list-none flex-col gap-1.5 overflow-x-auto bg-kumo-elevated px-5 py-4 font-mono text-xs text-kumo-default sm:px-6">
              {i.heures.map((h, n) => (
                <li key={n} className="flex gap-4 whitespace-nowrap"><span className="text-kumo-subtle">{h}</span>{etapes[n]?.titre} : terminé</li>
              ))}
              {i.phase === "echec" && <li className="flex gap-4 whitespace-nowrap text-kumo-danger"><span>{i.dernierSignal}</span>{i.signalement?.message}</li>}
            </ul>
          </Collapsible.Panel>
        </Collapsible.Root>
      )}
    </>
  );
}

/* ------------------------------------------------------------------------- Maquette */

function CommandesMaquette({ a, i }: { a: Appareil; i: Installation }) {
  if (i.phase !== "attente" && i.phase !== "encours") return null;
  const classe = "inline-flex min-h-8 cursor-pointer items-center justify-center rounded-md border border-dashed border-kumo-line px-3 text-sm text-kumo-default hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none";
  return (
    <div className="rounded-xl border border-dashed border-kumo-line p-4">
      <p className="mt-0 mb-3 flex items-center gap-1.5 text-sm text-kumo-subtle"><FlaskIcon size={14} />Maquette : simuler la suite</p>
      <div className="flex flex-col gap-2">
        <button type="button" className={classe} onClick={() => demarrerSimulation(a.id)}>{i.phase === "attente" ? "L’appareil démarre, tout va bien" : "Aller jusqu’à la réussite"}</button>
        <button type="button" className={classe} onClick={() => (i.phase === "attente" ? demarrerSimulation(a.id, "echec") : echouer(a.id))}>{i.phase === "attente" ? "L’appareil démarre, puis échoue" : "Faire échouer maintenant"}</button>
      </div>
    </div>
  );
}
