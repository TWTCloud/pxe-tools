import { Banner, Button, Collapsible, LinkButton, Loader, Meter, cn } from "@cloudflare/kumo";
import { ArrowRightIcon, CaretRightIcon, CheckIcon, FlaskIcon, MagnifyingGlassIcon, PlusIcon, WarningIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { TouchesMarques } from "../aide.tsx";
import { BadgeIssue, Cadre, LogoFamille, Page, TitreBloc, Touche, iconeAppareil } from "../composants.tsx";
import { etapesDe, famille, type Appareil } from "../donnees.ts";
import { ouvrirRecherche } from "../coquille.tsx";
import { faireApparaitre, nomAppareil, nomImage, useMaquette } from "../magasin.ts";
import { lien } from "../route.ts";

export function Accueil() {
  const { appareils, montrer } = useMaquette();
  if (appareils.length > 0) return <AccueilRempli />;
  return montrer.some((m) => m === "arrivee" || m === "arrivee-echec" || m === "reseau-coupe") ? <AccueilArrivee /> : <AccueilVide />;
}

/** Témoin du seul prérequis qui empêche tout le reste. */
function TemoinReseau() {
  const { traitementArrete, montrer } = useMaquette();
  const partiel = montrer.includes("reseau-partiel");
  const preparation = montrer.includes("arrivee");
  const coupe = montrer.includes("reseau-coupe");
  const echec = montrer.includes("arrivee-echec");
  return (
    <a
      href={lien(traitementArrete ? "/reglages/mises-a-jour" : "/reglages/demarrage-reseau")}
      title={preparation || coupe || echec ? undefined : partiel ? "En écoute sur 192.0.2.10. Suspendu sur 198.51.100.10 : vérifiez l’interface et son adresse." : "En écoute sur 192.0.2.10"}
      className="inline-flex min-h-7 items-center gap-2 rounded-full bg-kumo-base px-3 text-sm text-kumo-default no-underline ring ring-kumo-line hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"
    >
      <span className={cn("size-2 shrink-0 rounded-full", traitementArrete || echec ? "bg-kumo-danger" : partiel || preparation ? "bg-kumo-warning" : coupe ? "bg-kumo-fill" : "bg-kumo-success")} />
      {traitementArrete ? "Le service de traitement est arrêté" : partiel ? "Un réseau sur deux n’écoute pas" : preparation ? "Démarrage par le réseau en préparation" : echec ? "Démarrage par le réseau non activé" : coupe ? "Démarrage par le réseau désactivé" : "Démarrage par le réseau actif"}
      <CaretRightIcon size={12} className="text-kumo-subtle" />
    </a>
  );
}

/* ------------------------------------------------------------------------ Rempli */

function Ligne({ href, icone, titre, texte, fin, etiquette }: { href: string; icone: ReactNode; titre: string; texte: ReactNode; fin?: ReactNode; etiquette?: string }) {
  return (
    <li className="relative flex h-[62px] items-center gap-3 border-t border-kumo-hairline first:border-t-0">
      {icone}
      <span className="min-w-0 flex-1">
        <a href={href} aria-label={etiquette} className="block truncate text-base font-medium text-kumo-default no-underline after:absolute after:inset-x-[-8px] after:inset-y-0 after:rounded-lg hover:underline focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-kumo-brand">
          {titre}
        </a>
        <span className="block truncate text-sm text-kumo-subtle">{texte}</span>
      </span>
      {fin ?? <CaretRightIcon size={14} className="shrink-0 text-kumo-subtle" />}
    </li>
  );
}

function Colonne({ titre, nombre, href, lienTexte, vide, children }: { titre: string; nombre: number; href: string; lienTexte: string; vide: string; children: ReactNode }) {
  return (
    <section className="flex min-w-0 flex-col">
      <TitreBloc nombre={nombre}>{titre}</TitreBloc>
      {nombre === 0 ? <p className="m-0 border-t border-kumo-hairline py-4 text-sm text-kumo-subtle">{vide}</p> : <ul className="m-0 list-none border-t border-kumo-hairline p-0">{children}</ul>}
      <a href={href} className="mt-1 inline-flex min-h-8 items-center gap-1 self-start text-sm text-kumo-subtle no-underline hover:text-kumo-default hover:underline">
        {lienTexte}
      </a>
    </section>
  );
}

function AccueilRempli() {
  const { appareils, installations, images, activites, traitementArrete, montrer } = useMaquette();
  const prets = appareils.filter((a) => a.etat === "pret");
  const recentes = activites.filter((a) => a.issue === "reussie" || a.issue === "echec").slice(0, 4);
  const suivre = appareils.filter((a) => A_SUIVRE.includes(a.etat)).sort((a, b) => ordre(a) - ordre(b));

  const situation = (a: Appareil) => {
    const i = installations[a.id];
    if (a.etat === "echec") return "L’installation a échoué";
    if (a.etat === "inconnu") return "Résultat à vérifier";
    if (a.etat === "programmee") return "Attend d’être démarré";
    if (a.etat === "inventaire") return "Lecture du matériel";
    if (a.etat === "effacement") return "Effacement des disques";
    if (a.etat === "diagnostic") return "Test des disques";
    return `Installation, étape ${(i?.etape ?? 0) + 1} sur ${etapesDe(i?.imageId).length}`;
  };

  return (
    <Page className="max-w-[1024px] pt-10 md:pt-16">
      <div className="flex flex-col items-center text-center">
        <TemoinReseau />
        <h1 className="mt-5 mb-0 font-heading text-[32px] leading-[1.15] font-semibold tracking-[-0.025em] text-balance text-kumo-default md:text-[40px]">Quel appareil <span className="whitespace-nowrap">voulez-vous</span> installer ?</h1>
        <p className="mt-3 mb-0 max-w-[600px] text-lg text-balance text-kumo-subtle">
          Choisissez un appareil, puis le système à lui donner. TWT Deploy s’occupe du reste, par le réseau.
        </p>
        <div className="double-bordure mt-8 w-full max-w-[640px]">
          <button
            type="button"
            onClick={ouvrirRecherche}
            className="flex h-12 w-full cursor-pointer items-center gap-3 rounded-[10px] bg-kumo-base px-4 text-left text-base text-kumo-subtle ring ring-kumo-line hover:ring-kumo-fill focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"
          >
            <MagnifyingGlassIcon size={18} />
            <span className="min-w-0 flex-1 truncate">Rechercher un appareil, un système, un réglage…</span>
            <span className="flex gap-1 max-sm:hidden">
              <Touche>⌘</Touche>
              <Touche>K</Touche>
            </span>
          </button>
        </div>
      </div>

      {traitementArrete && <AlerteTraitement />}
      {!traitementArrete && montrer.includes("tache-lente") && (
        <Banner className="mt-8" variant="alert" title="Une tâche attend depuis plus de 5 minutes" description="Le service de traitement répond, mais ne l’a pas commencée."
          action={<LinkButton href={lien("/activite/serveur")} variant="secondary" size="sm">Voir la tâche</LinkButton>} />
      )}
      {!traitementArrete && !montrer.includes("tache-lente") && montrer.includes("alpine") && (
        <Banner className="mt-8" variant="alert" title="Le système de secours n’est pas prêt" description="Sans lui, les appareils ne peuvent pas être inventoriés. Préparez-le depuis les systèmes."
          action={<LinkButton href={lien("/systemes")} variant="secondary" size="sm">Voir les systèmes</LinkButton>} />
      )}

      <div className="mt-12 grid gap-x-10 gap-y-8 md:grid-cols-2 lg:grid-cols-3">
        <Colonne titre="Prêts à installer" nombre={prets.length} href={lien("/appareils?etat=prets")} lienTexte="Voir les appareils prêts" vide={appareils.some((a) => a.etat === "inventaire") ? "Un appareil arrive. Il sera prêt dès que TWT Deploy aura lu son matériel." : "Aucun appareil prêt. Démarrez-en un par le réseau : il apparaîtra ici."}>
          {prets.slice(0, 4).map((a) => {
            const Icone = iconeAppareil(a);
            return (
              <Ligne
                key={a.id}
                href={lien(`/appareils/${a.id}`)}
                icone={<Cadre><Icone size={18} /></Cadre>}
                titre={a.nom ?? a.modele}
                texte={<span className="donnee">{a.ip ?? a.mac}</span>}
                fin={
                  <LinkButton href={lien(`/appareils/${a.id}/installer`)} size="sm" variant="secondary" className="relative z-1" aria-label={`Installer ${nomAppareil(a)}`}>
                    Installer
                  </LinkButton>
                }
              />
            );
          })}
        </Colonne>
        <Colonne titre="À suivre" nombre={suivre.length} href={lien("/activite")} lienTexte="Voir toute l’activité" vide="Aucune installation en cours, aucun échec.">
          {suivre.slice(0, 4).map((a) => (
            <Ligne key={a.id} href={lien(`/appareils/${a.id}${["echec", "installation", "programmee"].includes(a.etat) ? "/suivi" : ["effacement", "diagnostic"].includes(a.etat) ? "/operation" : ""}`)} icone={<Temoin etat={a.etat} />} titre={nomAppareil(a)} texte={situation(a)} />
          ))}
        </Colonne>
        <Colonne titre="Systèmes disponibles" nombre={images.filter((i) => i.etat === "prete").length} href={lien("/systemes/catalogue")} lienTexte="Télécharger un autre système" vide="Aucun système. Téléchargez-en un depuis le catalogue.">
          {images.slice(0, 4).map((i) => (
            <Ligne
              key={i.id}
              href={lien("/systemes")}
              icone={<Cadre><LogoFamille id={i.famille} taille={20} /></Cadre>}
              titre={famille(i.famille).nom}
              texte={i.etat === "telechargement" ? `Téléchargement : ${i.progres} %` : i.etat === "attente" ? "Téléchargement en attente" : i.etat === "manquant" ? "Fichiers absents ou illisibles" : i.etat === "echec" ? "Échec du téléchargement" : i.version}
            />
          ))}
        </Colonne>
      </div>

      <section className={recentes.length ? "mt-12" : "hidden"}>
        <TitreBloc>Activité récente</TitreBloc>
        <ul className="m-0 mt-1 list-none overflow-hidden rounded-xl bg-kumo-base p-0 ring ring-kumo-hairline">
          {recentes.map((a) => {
            const appareil = appareils.find((x) => x.id === a.appareil);
            return (
              <li key={a.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                <span className="min-w-0 flex-1 basis-64">
                  <span className="text-base text-kumo-default">{a.titre}</span>
                  {appareil && <span className="text-base text-kumo-subtle">, {nomAppareil(appareil)}</span>}
                </span>
                <BadgeIssue issue={a.issue} />
                <span className="w-28 text-sm text-kumo-subtle sm:text-right" title={a.exact}>{a.quand}</span>
              </li>
            );
          })}
        </ul>
      </section>
    </Page>
  );
}

const A_SUIVRE: Appareil["etat"][] = ["echec", "inconnu", "installation", "effacement", "diagnostic", "programmee", "inventaire"];
const ordre = (a: Appareil) => A_SUIVRE.indexOf(a.etat);

function Temoin({ etat }: { etat: Appareil["etat"] }) {
  return (
    <Cadre>
      {["installation", "inventaire", "effacement", "diagnostic"].includes(etat) ? (
        <Loader size={16} aria-label="En cours" />
      ) : (
        <span role="img" aria-label={etat === "echec" ? "Échec" : "En attente"} className={cn("size-2.5 rounded-full", etat === "echec" ? "bg-kumo-danger" : "bg-kumo-warning")} />
      )}
    </Cadre>
  );
}

export function AlerteTraitement({ className }: { className?: string }) {
  return (
    <div role="alert" className={cn("mt-8 flex flex-wrap items-center gap-x-6 gap-y-3 rounded-xl bg-kumo-danger-tint px-4 py-3 ring ring-kumo-danger/30", className)}>
      <div className="min-w-0 flex-1 basis-72 text-base">
        <strong className="font-medium text-kumo-default">Les installations n’avancent plus.</strong>{" "}
        <span className="text-kumo-default">Le service qui traite les tâches ne répond pas. Sur le serveur, relancez le service <span className="donnee">pxe-tools-worker</span> ; les tâches en attente reprendront d’elles-mêmes.</span>
      </div>
      <LinkButton href={lien("/reglages/mises-a-jour")} variant="secondary" size="sm">Voir les services</LinkButton>
    </div>
  );
}

/* -------------------------------------------------------------------------- Vide */

function EtapeAccueil({ faite, encours, echec, plusTard, numero, titre, children, action }: { faite?: boolean; encours?: boolean; echec?: boolean; plusTard?: boolean; numero: number; titre: string; children: ReactNode; action?: ReactNode }) {
  return (
    <li className="flex gap-4 border-t border-kumo-hairline px-5 py-5 first:border-t-0">
      <span
        className={cn(
          "chiffres mt-px inline-flex size-6 shrink-0 items-center justify-center rounded-full text-xs font-medium",
          faite ? "bg-kumo-success-tint text-kumo-success" : echec ? "bg-kumo-danger-tint text-kumo-danger" : encours ? "" : plusTard ? "text-kumo-subtle ring ring-kumo-line" : "bg-kumo-contrast text-kumo-inverse",
        )}
      >
        {encours ? <Loader size={18} aria-label="En cours" /> : echec ? <WarningIcon size={13} weight="bold" aria-label="Échec" /> : faite ? <CheckIcon size={13} weight="bold" aria-label="Fait" /> : numero}
      </span>
      <div className="min-w-0 flex-1">
        <h2 className={cn("m-0 text-lg leading-6 font-medium", faite || plusTard ? "text-kumo-subtle" : "text-kumo-default")}>{titre}</h2>
        <div className="mt-0.5 text-base text-pretty text-kumo-subtle">{children}</div>
      </div>
      {action && <div className="shrink-0 max-sm:hidden">{action}</div>}
    </li>
  );
}

/** La première ouverture, juste après l’assistant : ce que le serveur finit seul, ce qu’il reste à faire. */
function AccueilArrivee() {
  const { montrer } = useMaquette();
  const echec = montrer.includes("arrivee-echec");
  const coupe = montrer.includes("reseau-coupe");
  const catalogue = (secondaire?: boolean) => <LinkButton href={lien("/systemes/catalogue")} variant={secondaire ? "secondary" : "primary"} size="sm">Ouvrir le catalogue</LinkButton>;
  const reglage = <LinkButton href={lien("/reglages/demarrage-reseau")} variant="secondary" size="sm">Activer…</LinkButton>;
  const reprise = <LinkButton href={lien("/systemes")} variant="primary" size="sm">Voir le téléchargement</LinkButton>;
  return (
    <Page className="max-w-[784px] pt-10 md:pt-16">
      <div className="flex flex-col items-center text-center">
        <TemoinReseau />
        <h1 className="mt-5 mb-0 font-heading text-[32px] leading-[1.15] font-semibold tracking-[-0.025em] text-balance text-kumo-default md:text-[40px]">{coupe ? "La console est à vous" : "Bientôt votre premier appareil"}</h1>
        <p className="mt-3 mb-0 max-w-[600px] text-lg text-balance text-kumo-subtle">
          {coupe ? "Votre réseau n’a pas changé. Regardez autour de vous, puis suivez ces étapes quand vous voudrez installer un appareil."
            : echec ? "Une étape s’est arrêtée. Rien n’est perdu, et votre réseau n’a pas changé."
            : "Pendant que le serveur finit de se préparer, choisissez le système à installer."}
        </p>
      </div>
      <div className="double-bordure mt-10">
        <ol className="m-0 list-none overflow-hidden rounded-[10px] bg-kumo-base p-0 ring ring-kumo-line">
          {coupe ? (
            <EtapeAccueil numero={1} titre="Activez le démarrage par le réseau" action={reglage}>
              C’est lui qui permet aux appareils de trouver TWT Deploy.
              <div className="mt-3 sm:hidden">{reglage}</div>
            </EtapeAccueil>
          ) : echec ? (
            <EtapeAccueil echec numero={1} titre="Alpine Linux n’a pas pu être téléchargé" action={reprise}>
              Ce petit système identifie vos appareils ; sans lui, le réseau reste désactivé. Vérifiez l’accès à Internet du serveur, puis relancez.
              <div className="mt-3 sm:hidden">{reprise}</div>
            </EtapeAccueil>
          ) : (
            <EtapeAccueil encours numero={1} titre="Le serveur se prépare">
              Il télécharge Alpine Linux, le petit système qui identifie vos appareils, puis active le réseau tout seul.
              <Meter label="Téléchargement" value={42} customValue="42 %" className="mt-4 w-full" indicatorClassName="bg-kumo-contrast bg-none" />
            </EtapeAccueil>
          )}
          <EtapeAccueil plusTard={coupe} numero={2} titre="Choisissez un système à installer" action={catalogue(coupe || echec)}>
            Debian, Ubuntu, Windows et d’autres. Il sera gardé sur ce serveur.
            <div className="mt-3 sm:hidden">{catalogue(coupe || echec)}</div>
          </EtapeAccueil>
          <EtapeAccueil plusTard numero={3} titre="Démarrez l’appareil par le réseau">Les touches à presser s’afficheront ici dès que tout sera prêt.</EtapeAccueil>
        </ol>
      </div>
    </Page>
  );
}

function AccueilVide() {
  const { images, montrer } = useMaquette();
  const [aide, setAide] = useState(false);
  const image = images[0];
  return (
    <Page className="max-w-[784px] pt-10 md:pt-16">
      <div className="flex flex-col items-center text-center">
        <TemoinReseau />
        <h1 className="mt-5 mb-0 font-heading text-[32px] leading-[1.15] font-semibold tracking-[-0.025em] text-balance text-kumo-default md:text-[40px]">Démarrez votre premier appareil par le réseau</h1>
        <p className="mt-3 mb-0 max-w-[600px] text-lg text-balance text-kumo-subtle">
          TWT Deploy installe un système sur un ordinateur sans clé USB. Tout est prêt de ce côté : il ne manque que l’appareil.
        </p>
      </div>

      <div className="double-bordure mt-10">
        <ol className="m-0 list-none overflow-hidden rounded-[10px] bg-kumo-base p-0 ring ring-kumo-line">
          <EtapeAccueil faite={!montrer.includes("reseau-partiel")} numero={1} titre={montrer.includes("reseau-partiel") ? "Le serveur ne répond pas sur tous les réseaux" : "Le serveur répond sur le réseau"} action={<LinkButton href={lien("/reglages/demarrage-reseau")} variant="ghost" size="sm">Régler</LinkButton>}>
            {montrer.includes("reseau-partiel")
              ? <>Il écoute sur <span className="donnee">192.0.2.10</span>, mais pas sur <span className="donnee">198.51.100.10</span>. Vérifiez cette interface.</>
              : <>Il écoute sur <span className="donnee">192.0.2.10</span>. Votre routeur garde ses réglages.</>}
          </EtapeAccueil>
          <EtapeAccueil faite={Boolean(image)} numero={2} titre={image ? "Un système est prêt à installer" : "Téléchargez un système"} action={<LinkButton href={lien("/systemes/catalogue")} variant="ghost" size="sm">En ajouter</LinkButton>}>
            {image ? `${nomImage(image)} est sur ce serveur. Vous pourrez en choisir un autre.` : "Choisissez-en un dans le catalogue."}
          </EtapeAccueil>
          <EtapeAccueil numero={3} titre="Démarrez l’appareil à installer">
            Branchez-le par câble au même réseau que ce serveur, puis allumez-le en appuyant plusieurs fois sur la touche de sa marque. Dans le menu qui s’affiche, choisissez « Network Boot », « PXE » ou « LAN ».
            <div className="mt-4 rounded-lg p-4 ring ring-kumo-hairline">
              <TouchesMarques />
            </div>
          </EtapeAccueil>
          <li className="flex flex-wrap items-center gap-x-3 gap-y-2 border-t border-kumo-hairline bg-kumo-elevated px-5 py-3.5">
            <Loader size={16} aria-hidden="true" />
            <span className="min-w-0 flex-1 text-base text-kumo-default" role="status">En attente d’un appareil. Cette page se met à jour seule.</span>
            <button type="button" onClick={faireApparaitre} className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-dashed border-kumo-line px-2 text-xs text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
              <FlaskIcon size={13} />
              Maquette : le faire apparaître
            </button>
          </li>
        </ol>
      </div>

      <div className="mt-5 px-1">
        <Collapsible.Root open={aide} onOpenChange={setAide}>
          <Collapsible.Trigger
            render={
              <Button variant="ghost" size="sm">
                <CaretRightIcon size={14} className={cn("transition-transform duration-200", aide && "rotate-90")} />
                L’appareil n’apparaît pas ?
              </Button>
            }
          />
          <Collapsible.Panel>
            <ul className="mt-2 mb-0 flex list-none flex-col gap-3 pl-8 text-base text-pretty text-kumo-subtle">
              <li><strong className="font-medium text-kumo-default">Il démarre sur son disque.</strong> Recommencez en appuyant sur la touche dès l’allumage. Certains modèles demandent d’activer « Network Boot » dans les réglages du BIOS.</li>
              <li><strong className="font-medium text-kumo-default">Il ne trouve pas de serveur.</strong> Vérifiez le câble, et que l’appareil est branché au même réseau que ce serveur, sans passer par le Wi-Fi.</li>
              <li><strong className="font-medium text-kumo-default">Votre réseau est plus complexe.</strong> <a href={lien("/reglages/demarrage-reseau")} className="text-kumo-link">Vérifiez le démarrage par le réseau</a> dans les réglages.</li>
            </ul>
          </Collapsible.Panel>
        </Collapsible.Root>
        <a href={lien("/appareils?ajouter=1")} className="mt-1 inline-flex h-8 items-center gap-1.5 px-2.5 text-sm font-medium text-kumo-default no-underline hover:underline">
          <PlusIcon size={14} /> Déclarer un appareil à l’avance avec son adresse MAC <ArrowRightIcon size={12} className="text-kumo-subtle" />
        </a>
      </div>
    </Page>
  );
}
