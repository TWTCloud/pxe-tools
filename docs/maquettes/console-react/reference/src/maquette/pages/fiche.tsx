import { Banner, Button, Collapsible, DropdownMenu, InputArea, LinkButton, Radio, Select, Switch, Table, Tabs, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, CaretDownIcon, CaretRightIcon, ClockIcon, DownloadSimpleIcon, EraserIcon, HeartbeatIcon, LifebuoyIcon, PowerIcon, StopIcon, TrashIcon, WarningIcon,
  WarningOctagonIcon,
} from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { BadgeEtat, BadgeIssue, Carte, Copiable, Details, ETATS, Page, iconeAppareil } from "../composants.tsx";
import { etapesDe, type Appareil, type Disque } from "../donnees.ts";
import { de, annoncer, annulerInstallation, annulerTest, demander, majAppareil, nomAppareil, nomImage, trouverImage, useMaquette } from "../magasin.ts";
import { aller, lien, useRoute } from "../route.ts";
import { FenetreAction, actionsRefusees, type DemandeAction, type NomAction } from "./actions.tsx";
import { aUnSuivi, estInstallable } from "./appareils.tsx";
import { ListeActivites } from "./activite.tsx";
import { Schema } from "./schema.tsx";
import { ChoixApresCloture, ConfirmerAnnulation } from "./suivi.tsx";

const ONGLETS = [
  { value: "", label: "Vue d’ensemble" },
  { value: "materiel", label: "Matériel" },
  { value: "disques", label: "Disques" },
  { value: "activite", label: "Activité" },
  { value: "reglages", label: "Réglages" },
];

export function Fiche({ appareil: a }: { appareil: Appareil }) {
  const { segments } = useRoute();
  const onglet = segments[2] ?? "";
  const [action, setAction] = useState<DemandeAction | null>(null);
  const agir = (nom: NomAction) => setAction({ nom, appareils: [a] });
  const refus = actionsRefusees(a);
  const onglets = useRef<HTMLDivElement>(null);
  // Kumo ne fait défiler ses onglets qu’au clic : sur petit écran, l’onglet de la page ouverte resterait sous la flèche.
  // La position de défilement appartient au DOM, et la liste n’est défilable qu’une fois mesurée par Kumo.
  useEffect(() => {
    const liste = onglets.current?.querySelector("[role=tablist]");
    if (!liste) return;
    const observateur = new ResizeObserver(() => liste.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" }));
    observateur.observe(liste);
    return () => observateur.disconnect();
  }, [onglet]);

  return (
    <>
      <div className="sticky top-0 z-10 flex shrink-0 flex-wrap items-center gap-x-4 gap-y-2 border-b border-kumo-hairline bg-kumo-canvas px-4 py-2.5 md:px-8">
        <div ref={onglets} className="-m-1 min-w-0 max-w-full overflow-x-auto p-1 [scrollbar-width:none]" data-debord>
          <Tabs tabs={ONGLETS} value={onglet} onValueChange={(v) => aller(`/appareils/${a.id}${v ? `/${v}` : ""}`)} />
        </div>
        <div className="ml-auto flex gap-2 whitespace-nowrap max-sm:w-full max-sm:[&>*]:grow max-sm:[&>*]:justify-center">
          <DropdownMenu>
            <DropdownMenu.Trigger render={<Button variant="secondary" disabled={refus.alimentation}><PowerIcon size={16} />Actions<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
            <DropdownMenu.Content className="min-w-72">
              <DropdownMenu.Item icon={ArrowClockwiseIcon} onClick={() => agir("redemarrer")}>Redémarrer…</DropdownMenu.Item>
              <DropdownMenu.Item icon={StopIcon} onClick={() => agir("arreter")}>Arrêter…</DropdownMenu.Item>
              <DropdownMenu.Item icon={ArrowClockwiseIcon} disabled={refus.autres} onClick={() => agir("inventaire")}>Refaire l’inventaire…</DropdownMenu.Item>
              {a.secours ? (
                <DropdownMenu.Item icon={LifebuoyIcon} onClick={() => agir("quitter-secours")}>Quitter le mode récupération…</DropdownMenu.Item>
              ) : (
                <DropdownMenu.Item icon={LifebuoyIcon} disabled={refus.autres} onClick={() => agir("secours")}>Démarrer en mode récupération…</DropdownMenu.Item>
              )}
              <DropdownMenu.Separator />
              <DropdownMenu.Item icon={HeartbeatIcon} disabled={refus.autres} onClick={() => agir("tester")}>Tester les disques…</DropdownMenu.Item>
              <DropdownMenu.Item icon={EraserIcon} variant="danger" disabled={refus.autres} onClick={() => agir("effacer")}>Effacer des disques…</DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu>
          {aUnSuivi(a) ? (
            <LinkButton href={lien(`/appareils/${a.id}/suivi`)} variant="primary">Suivre l’installation</LinkButton>
          ) : estInstallable(a) ? (
            <LinkButton href={lien(`/appareils/${a.id}/installer`)} variant="primary" icon={DownloadSimpleIcon}>Installer un système</LinkButton>
          ) : null}
        </div>
      </div>

      <Page>
        <h1 className="sr-only">{nomAppareil(a)}</h1>
        <Situation a={a} agir={agir} />
        {onglet === "" && <VueEnsemble a={a} />}
        {onglet === "materiel" && <Materiel a={a} />}
        {onglet === "disques" && <Disques a={a} agir={agir} />}
        {onglet === "activite" && <Activites a={a} />}
        {onglet === "reglages" && <Reglages a={a} agir={agir} />}
      </Page>
      <FenetreAction demande={action} fermer={() => setAction(null)} />
    </>
  );
}

/* ---------------------------------------------------------------------- Situation */

// Kumo garde les actions à droite du texte, qui devient une colonne illisible sur un téléphone.
const EMPILEE = "max-sm:[&>div]:flex-col max-sm:[&>div]:items-start max-sm:[&>div]:gap-3";

/** Ce qui se passe maintenant, et quoi faire. Une seule bannière à la fois. */
function Situation({ a, agir }: { a: Appareil; agir: (nom: NomAction) => void }) {
  const { installations, demandes } = useMaquette();
  const [annuler, setAnnuler] = useState(false);
  const installation = installations[a.id];
  const image = trouverImage(installation?.imageId);
  const demande = demandes[a.id];
  const suivi = lien(`/appareils/${a.id}/suivi`);
  const etapes = etapesDe(installation?.imageId);

  let banniere = null;
  if (a.etat === "echec")
    banniere = (
      <Banner className={EMPILEE} variant="error" icon={<WarningOctagonIcon size={18} weight="fill" />} title={`L’installation${image ? ` ${de(nomImage(image))}` : ""} a échoué`}
        description={`${installation?.signalement?.message ?? "L’appareil a signalé une erreur."} Refaites l’inventaire, puis relancez l’installation.`}
        action={<><LinkButton href={suivi} size="sm" variant="ghost">Comprendre</LinkButton><Button size="sm" variant="secondary" onClick={() => agir("inventaire")}>Refaire l’inventaire</Button></>} />
    );
  else if (a.etat === "inconnu")
    banniere = (
      <Banner className={EMPILEE} variant="alert" icon={<WarningOctagonIcon size={18} />} title="Comment cette installation s’est-elle terminée ?"
        description="Le suivi a été clôturé avant la fin. Regardez l’écran de l’appareil, puis indiquez ce que vous y voyez. S’il annonce lui-même la fin, elle sera enregistrée."
        action={<ChoixApresCloture a={a} taille="sm" />} />
    );
  else if (a.etat === "programmee")
    banniere = (
      <Banner className={EMPILEE} variant="alert" icon={<ClockIcon size={18} />} title={`${image ? nomImage(image) : "Un système"} sera installé au prochain démarrage`}
        description="Démarrez l’appareil par le réseau, ou redémarrez-le. Rien n’est effacé avant."
        action={<><Button size="sm" variant="ghost" onClick={() => setAnnuler(true)}>Annuler l’installation</Button><LinkButton href={suivi} size="sm" variant="secondary">Suivre</LinkButton></>} />
    );
  else if (a.etat === "installation")
    banniere = (
      <Banner className={EMPILEE} icon={<DownloadSimpleIcon size={18} />} title={`${image ? nomImage(image) : "Le système"} s’installe : étape ${(installation?.etape ?? 0) + 1} sur ${etapes.length}`}
        description={etapes[installation?.etape ?? 0]?.aide} action={<LinkButton href={suivi} size="sm" variant="secondary">Suivre</LinkButton>} />
    );
  else if (a.etat === "inventaire")
    banniere = <Banner title="PXE Tools lit le matériel de cet appareil" description="S’il n’a pas redémarré tout seul, redémarrez-le à la main. La lecture prend ensuite une à deux minutes." />;
  else if (a.etat === "effacement")
    banniere = <Banner variant="alert" title="Effacement des disques en cours" description="Si l’appareil n’a pas redémarré tout seul, redémarrez-le à la main. L’effacement ne s’annule pas." />;
  else if (a.etat === "diagnostic")
    banniere = <Banner className={EMPILEE} title="Test des disques en cours" description="Si l’appareil n’a pas redémarré tout seul, redémarrez-le à la main."
      action={<Button size="sm" variant="secondary" onClick={() => { annulerTest(a.id); annoncer("Test annulé", nomAppareil(a), "default"); }}>Annuler le test</Button>} />;
  else if (a.etat === "aInventorier")
    banniere = <Banner className={EMPILEE} variant="alert" title="Le matériel de cet appareil n’est pas connu" description="Il a été vu sur le réseau. Refaites l’inventaire avant de l’installer."
      action={<Button size="sm" variant="secondary" onClick={() => agir("inventaire")}>Refaire l’inventaire</Button>} />;
  else if (a.etat === "attendu")
    banniere = <Banner title="Cet appareil n’a pas encore démarré par le réseau" description="Allumez-le et choisissez « Network Boot » dans son menu de démarrage. Son matériel s’affichera ici." />;
  else if (demande)
    banniere = (
      <Banner className={EMPILEE} icon={<ClockIcon size={18} />} title={demande.libelle} description={demande.explication}
        action={<Button size="sm" variant="secondary" onClick={() => { demander(a.id, null); annoncer("Demande annulée", nomAppareil(a), "default"); }}>Annuler la demande</Button>} />
    );
  else if (a.secours)
    banniere = <Banner className={EMPILEE} icon={<LifebuoyIcon size={18} />} title="Mode récupération" description="L’appareil lance le système de secours à chaque démarrage par le réseau."
      action={<Button size="sm" variant="secondary" onClick={() => agir("quitter-secours")}>Quitter ce mode</Button>} />;

  const Icone = iconeAppareil(a);
  return (
    <div className="mb-5 flex flex-col gap-4">
      {banniere}
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-xl bg-kumo-base px-4 py-2.5 ring ring-kumo-hairline">
        <Icone size={18} className="shrink-0 text-kumo-subtle" />
        <span className="text-base font-medium text-kumo-default">{a.modele ? `${a.marque} ${a.modele}` : "Modèle encore inconnu"}</span>
        <BadgeEtat etat={a.etat} />
        {a.ip && <Copiable valeur={a.ip} />}
        <span className="ml-auto text-sm text-kumo-subtle max-sm:ml-0" title={a.vuExact}>
          {a.vu === "jamais" ? "Ajouté " + a.ajoute : `Dernier démarrage par le réseau ${a.vu}`}
        </span>
      </div>
      <ConfirmerAnnulation ouvert={annuler} fermer={() => setAnnuler(false)} surAction={() => { annulerInstallation(a.id); annoncer("Installation annulée", "Rien n’a été modifié sur l’appareil."); }} />
    </div>
  );
}

/* ------------------------------------------------------------------ Vue d'ensemble */

function VueEnsemble({ a }: { a: Appareil }) {
  const { activites } = useMaquette();
  const siennes = activites.filter((x) => x.appareil === a.id).slice(0, 4);
  return (
    <>
      <Schema a={a} />
      <div className="mt-5 grid items-start gap-5 lg:grid-cols-3">
        <Carte className="lg:col-span-2" titre="Dernières opérations" corps="p-0" commande={<LinkButton href={lien(`/appareils/${a.id}/activite`)} variant="ghost" size="xs">Tout voir</LinkButton>}>
          {siennes.length === 0 ? (
            <p className="m-0 px-4 py-6 text-base text-kumo-subtle">Aucune opération pour le moment.</p>
          ) : (
            <ul className="m-0 list-none p-0">
              {siennes.map((x) => (
                <li key={x.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                  <span className="min-w-0 flex-1 basis-56">
                    <span className="block text-base text-kumo-default">{x.titre}</span>
                    {x.detail && <span className="block text-sm text-pretty text-kumo-subtle">{x.detail}</span>}
                  </span>
                  <BadgeIssue issue={x.issue} />
                  <span className="w-28 text-sm text-kumo-subtle sm:text-right" title={x.exact}>{x.quand}</span>
                </li>
              ))}
            </ul>
          )}
        </Carte>
        <div className="flex flex-col gap-5">
          <Carte titre="Détails" commande={<LinkButton href={lien(`/appareils/${a.id}/materiel`)} variant="ghost" size="xs">Matériel</LinkButton>}>
            <Details
              lignes={[
                { libelle: "Adresse MAC", valeur: <Copiable valeur={a.mac} /> },
                ...(a.serie ? [{ libelle: "Numéro de série", valeur: <Copiable valeur={a.serie} /> }] : []),
                ...(a.processeur ? [{ libelle: "Processeur", valeur: a.processeur }] : []),
                { libelle: "Ajouté", valeur: a.ajoute },
              ]}
            />
          </Carte>
          <Note a={a} />
        </div>
      </div>
    </>
  );
}

function Note({ a }: { a: Appareil }) {
  const [edition, setEdition] = useState(false);
  const [texte, setTexte] = useState(a.note ?? "");
  useEffect(() => { setTexte(a.note ?? ""); setEdition(false); }, [a.id, a.note]);
  return (
    <Carte titre="Note" commande={!edition && <Button variant="ghost" size="xs" onClick={() => setEdition(true)}>{a.note ? "Modifier" : "Ajouter"}</Button>}>
      {edition ? (
        <div className="flex flex-col gap-3">
          <InputArea aria-label="Note" value={texte} onChange={(e) => setTexte(e.target.value)} rows={3} placeholder="Où il se trouve, à quoi il sert…" />
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" onClick={() => setEdition(false)}>Annuler</Button>
            <Button size="sm" variant="primary" onClick={() => { majAppareil(a.id, { note: texte.trim() }); setEdition(false); annoncer("Note enregistrée"); }}>Enregistrer</Button>
          </div>
        </div>
      ) : (
        <p className={cn("m-0 text-base text-pretty", a.note ? "text-kumo-default" : "text-kumo-subtle")}>{a.note || "Rien de noté. Par exemple : où il se trouve, à quoi il sert."}</p>
      )}
    </Carte>
  );
}

/* ----------------------------------------------------------------------- Matériel */

function Inconnu() {
  return (
    <div className="rounded-xl px-6 py-14 text-center ring ring-kumo-hairline">
      <p className="m-0 text-base font-medium text-kumo-default">Le matériel n’est pas encore connu</p>
      <p className="mx-auto mt-1 mb-0 max-w-md text-base text-pretty text-kumo-subtle">Il s’affichera ici dès que l’inventaire sera terminé.</p>
    </div>
  );
}

function Materiel({ a }: { a: Appareil }) {
  if (!a.modele || a.disques.length === 0) return <Inconnu />;
  return (
    <div className="flex flex-col gap-5">
      <div className="grid items-start gap-5 lg:grid-cols-2">
        <Carte titre="Machine">
          <Details lignes={[
            { libelle: "Fabricant", valeur: a.marque }, { libelle: "Modèle", valeur: a.modele }, { libelle: "Numéro de série", valeur: <Copiable valeur={a.serie} /> },
            { libelle: "Carte mère", valeur: a.carteMere }, { libelle: "Carte graphique", valeur: a.graphique },
          ]} />
        </Carte>
        <Carte titre="Calcul et mémoire">
          <Details lignes={[
            { libelle: "Processeur", valeur: a.processeur }, { libelle: "Cœurs", valeur: a.coeurs }, { libelle: "Mémoire", valeur: a.memoire },
            { libelle: "Barrettes", valeur: <span className="flex flex-col">{a.barrettes.map((b, i) => <span key={i}>{b}</span>)}</span> },
          ]} />
        </Carte>
      </div>
      <Carte titre="Réseau" corps="@container p-0">
        <Table className="tableau">
          <Table.Header variant="compact"><Table.Row><Table.Head>Port</Table.Head><Table.Head>Adresse MAC</Table.Head><Table.Head className="@max-[500px]:hidden">Débit</Table.Head></Table.Row></Table.Header>
          <Table.Body>
            {a.reseau.map((r) => (
              <Table.Row key={r.mac}>
                <Table.Cell><span className="block whitespace-nowrap">{r.nom}</span><span className="block text-sm whitespace-nowrap text-kumo-subtle">{r.modele}</span><span className="block text-sm text-kumo-subtle @min-[500px]:hidden">{r.debit}</span></Table.Cell>
                <Table.Cell><Copiable valeur={r.mac} /></Table.Cell>
                <Table.Cell className="@max-[500px]:hidden"><span className={cn("whitespace-nowrap", !r.branche && "text-kumo-subtle")}>{r.debit}</span></Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      </Carte>
      <Carte titre="Démarrage et sécurité">
        <Details lignes={[
          { libelle: "Micrologiciel", valeur: a.micrologiciel === "UEFI" ? "UEFI" : "BIOS (ancien) : seul Debian peut y être installé" },
          { libelle: "Secure Boot", valeur: a.secureBoot ? "Activé" : "Désactivé" }, { libelle: "Puce de sécurité (TPM)", valeur: a.tpm },
        ]} />
      </Carte>
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm text-kumo-subtle">
        <span>Relevé {a.vuExact}.</span>
        <Button variant="ghost" size="sm" icon={DownloadSimpleIcon} onClick={() => annoncer("Maquette", "Le relevé complet serait téléchargé (JSON).", "info")}>Télécharger le relevé complet (JSON)</Button>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------------ Disques */

function Disques({ a, agir }: { a: Appareil; agir: (nom: NomAction) => void }) {
  const refus = actionsRefusees(a);
  if (a.disques.length === 0) return <Inconnu />;
  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="m-0 max-w-xl text-base text-pretty text-kumo-subtle">Lu au dernier inventaire. La santé et le contenu sont estimés d’après le relevé SMART et les partitions.</p>
        <div className="flex gap-2">
          <Button variant="secondary" size="sm" disabled={refus.autres} onClick={() => agir("tester")}>Tester les disques…</Button>
          <Button variant="secondary-destructive" size="sm" disabled={refus.autres} onClick={() => agir("effacer")}>Effacer des disques…</Button>
        </div>
      </div>
      {a.disques.map((d) => <CarteDisque key={d.id} d={d} />)}
    </div>
  );
}

function CarteDisque({ d }: { d: Disque }) {
  const [ouvert, setOuvert] = useState(false);
  const surveiller = d.sante === "a-surveiller";
  return (
    <Carte titre={<span className="donnee">{d.chemin}</span>} corps="p-0" commande={d.systeme ? <span className="text-sm text-kumo-subtle">Système probable</span> : undefined}>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-3 p-4">
        <span className="min-w-0 flex-1 basis-56">
          <span className="block text-lg font-medium">{d.taille}</span>
          <span className="block text-base text-kumo-subtle">{d.type}, {d.modele}</span>
        </span>
        <span className="flex items-center gap-2 text-base">
          {surveiller ? <WarningIcon size={16} weight="fill" className="text-kumo-warning" /> : <span className="size-2 rounded-full bg-kumo-success" />}
          {surveiller ? "À surveiller" : "En bonne santé"}
        </span>
      </div>
      {surveiller && (
        <p className="m-0 border-t border-kumo-hairline px-4 py-3 text-base text-pretty">Le disque a déjà remplacé {d.secteurs} zones défectueuses. Il fonctionne encore : gardez une copie de vos fichiers et prévoyez son remplacement.</p>
      )}
      <div className="border-t border-kumo-hairline">
        {d.partitions.length === 0 ? (
          <p className="m-0 px-4 py-3 text-base text-kumo-subtle">Aucun fichier détecté sur ce disque.</p>
        ) : (
          <ul className="m-0 list-none p-0">
            {d.partitions.map((p) => (
              <li key={p.nom} className="flex items-baseline justify-between gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
                <span className="min-w-0">{p.contenu}</span>
                <span className="chiffres shrink-0 text-kumo-subtle">{p.taille}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
      <Collapsible.Root open={ouvert} onOpenChange={setOuvert} className="border-t border-kumo-hairline">
        <Collapsible.Trigger render={<button type="button" className="flex h-10 w-full cursor-pointer items-center gap-2 px-4 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />Relevé de santé (SMART)</button>} />
        <Collapsible.Panel>
          <Details className="px-4 pb-4" lignes={[
            { libelle: "Numéro de série", valeur: <Copiable valeur={d.serie} /> }, { libelle: "Temps de fonctionnement", valeur: d.heures },
            { libelle: "Température", valeur: d.temperature }, { libelle: "Zones remplacées", valeur: d.secteurs === 0 ? "Aucune" : String(d.secteurs) },
          ]} />
        </Collapsible.Panel>
      </Collapsible.Root>
    </Carte>
  );
}

/* ----------------------------------------------------------------------- Activité */

function Activites({ a }: { a: Appareil }) {
  const { activites } = useMaquette();
  return <ListeActivites activites={activites.filter((x) => x.appareil === a.id)} sansAppareil />;
}

/* ----------------------------------------------------------------------- Réglages */

function Reglages({ a, agir }: { a: Appareil; agir: (nom: NomAction) => void }) {
  const [local, setLocal] = useState(true);
  const [protocole, setProtocole] = useState("http");
  const [etat, setEtat] = useState<string>(a.etat);
  const [avance, setAvance] = useState(false);
  return (
    <div className="mx-auto flex max-w-[792px] flex-col gap-5">
      <Carte titre="Démarrage sur son disque" commande={<Switch aria-label="Démarrage sur son disque" size="sm" checked={local} onCheckedChange={(v) => { setLocal(v); annoncer("Réglage enregistré", v ? "L’appareil démarre sur son disque quand rien n’est prévu." : "L’appareil restera dans le menu de PXE Tools."); }} />}>
        <p className="m-0 text-base text-pretty text-kumo-default">Une fois un système installé, quand l’appareil passe par le réseau et qu’aucune opération n’est prévue, PXE Tools le laisse démarrer normalement.</p>
        {a.etat !== "installe" && <p className="mt-2 mb-0 text-sm text-pretty text-kumo-subtle">Sans effet pour l’instant : aucun système n’est noté installé sur cet appareil.</p>}
      </Carte>
      <Carte titre="Adresse réservée">
        <p className="m-0 text-base text-pretty text-kumo-default">Aucune. Elle se réserve au moment d’installer Debian, quand PXE Tools distribue lui-même les adresses du réseau.</p>
      </Carte>
      <Collapsible.Root open={avance} onOpenChange={setAvance}>
        <Collapsible.Trigger render={<Button variant="ghost" size="sm"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Réglages avancés</Button>} />
        <Collapsible.Panel>
          <div className="flex flex-col gap-5 pt-3 pb-px">
            <Carte titre="Envoi des fichiers de démarrage">
              <Radio.Group legend="Méthode" value={protocole} onValueChange={(v) => { setProtocole(String(v)); annoncer("Réglage enregistré"); }}>
                <Radio.Item value="http" label="HTTP, rapide (conseillé)" />
                <Radio.Item value="tftp" label="TFTP, pour un appareil ancien qui ne démarre pas en HTTP" />
              </Radio.Group>
            </Carte>
            <Carte titre="Corriger l’état affiché" commande={<Button size="sm" variant="secondary" disabled={etat === a.etat} onClick={() => { majAppareil(a.id, { etat: etat as Appareil["etat"] }); annoncer("État corrigé", ETATS[etat as Appareil["etat"]].libelle); }}>Corriger</Button>}>
              <Select label="État" value={etat} onValueChange={(v) => setEtat(String(v))} className="w-full" items={{ [a.etat]: ETATS[a.etat].libelle, pret: ETATS.pret.libelle, installe: ETATS.installe.libelle }}
                description="Utile si l’appareil a changé sans passer par PXE Tools. Cela clôture aussi le suivi en cours, sans rien arrêter sur l’appareil." />
            </Carte>
          </div>
        </Collapsible.Panel>
      </Collapsible.Root>
      <Carte titre="Supprimer l’appareil" commande={<Button size="sm" variant="secondary-destructive" icon={TrashIcon} onClick={() => agir("supprimer")}>Supprimer…</Button>}>
        <p className="m-0 text-base text-pretty text-kumo-default">PXE Tools oublie sa fiche et son historique. L’ordinateur n’est pas modifié, et réapparaîtra s’il démarre à nouveau par le réseau.</p>
      </Carte>
    </div>
  );
}
