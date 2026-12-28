/** L’accueil : quel appareil installer, ce qui est à suivre, et le seul prérequis qui empêche le reste. */
import { source } from "@donnees";
import { Banner, Collapsible, LinkButton, Loader, Meter, cn } from "@cloudflare/kumo";
import { CaretRightIcon, CheckIcon, MagnifyingGlassIcon, WarningIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { TouchesMarques } from "../aide.tsx";
import { useLecture } from "../api/lecture.ts";
import { APPAREILS_AU_PLUS } from "../api/source.ts";
import type { Accueil as DonneesAccueil, Activite, AppareilListe, EtatAppareil, ListeAppareils } from "../api/types.ts";
import { BadgeIssue, Cadre, GENRES, LogoFamille, Page, Touche, iconeAppareil, nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { ouvrirRecherche } from "../recherche.tsx";
import { lien } from "../route.ts";
import { depuis } from "../temps.ts";
import { estInstallable, suiviDe } from "./appareils.tsx";

// Triés par urgence, les cent premiers contiennent tout ce qui est à suivre.
const lireParc = () => source.liste({ sort: "state", page: 1, per_page: APPAREILS_AU_PLUS });
const lireRecentes = () => source.activite({ page: 1 });

export function Accueil() {
  const moi = useMoi();
  const appareils = peut(moi, "devices.read");
  const accueil = useLecture(source.accueil, 10_000);
  const parc = useLecture(appareils ? lireParc : null, 10_000);
  const recentes = useLecture(peut(moi, "activity.read") ? lireRecentes : null, 10_000);
  const erreur = accueil.erreur ?? parc.erreur ?? recentes.erreur;

  if (!moi || !accueil.donnees || (appareils && !parc.donnees))
    return (
      <Page>
        {erreur ? <p role="alert" className="m-0 text-base text-kumo-default">{erreur.message}</p> : <div className="flex justify-center py-14"><Loader aria-label="Chargement de l’accueil" /></div>}
      </Page>
    );
  return <VueAccueil accueil={accueil.donnees} parc={parc.donnees} recentes={recentes.donnees?.items ?? []} />;
}

export function VueAccueil({ accueil, parc, recentes }: { accueil: DonneesAccueil; parc: ListeAppareils | undefined; recentes: Activite[] }) {
  if (parc && parc.counts.all === 0) {
    const arrivee = arriveeDe(accueil.network);
    return arrivee ? <AccueilArrivee accueil={accueil} arrivee={arrivee} /> : <AccueilVide accueil={accueil} />;
  }
  return <AccueilRempli accueil={accueil} parc={parc} recentes={recentes} />;
}

/** Le service arrêté passe devant le réseau : sans lui, rien n’avance. */
function Temoin({ accueil }: { accueil: DonneesAccueil }) {
  const { network, worker } = accueil;
  if (!network && !worker) return null;
  const { preparation } = network ?? {};
  const ton = worker?.kind === "silent" || preparation?.failed || network?.tone === "failed" ? "bg-kumo-danger" : preparation ? "bg-kumo-warning" : network?.ready && !worker ? "bg-kumo-success" : network?.active === false && !worker ? "bg-kumo-fill" : "bg-kumo-warning";
  const reseau = preparation ? (preparation.failed ? "Démarrage par le réseau non activé" : "Démarrage par le réseau en préparation") : network?.ready ? "Démarrage par le réseau actif" : `Démarrage par le réseau : ${network?.summary.toLowerCase()}`;
  return (
    <a
      href={lien(worker ? "/activite/serveur" : "/reglages/demarrage-reseau")}
      title={network?.networks.map((n) => `${n.status} sur ${n.address}`).join(". ")}
      className="inline-flex min-h-7 items-center gap-2 rounded-full bg-kumo-base px-3 text-sm text-kumo-default no-underline ring ring-kumo-line hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"
    >
      <span className={cn("size-2 shrink-0 rounded-full", ton)} />
      {worker?.title ?? reseau}
      <CaretRightIcon size={12} className="text-kumo-subtle" />
    </a>
  );
}

function Alertes({ accueil }: { accueil: DonneesAccueil }) {
  const { worker, setup } = accueil;
  return (
    <>
      {worker && <Banner className="mt-8" variant={worker.kind === "silent" ? "error" : "alert"} title={worker.title} description={worker.text} />}
      {setup && (
        <Banner className="mt-4" variant="alert" title={setup.message}
          action={<LinkButton href={lien(setup.page)} variant="secondary" size="sm">{setup.action}</LinkButton>} />
      )}
    </>
  );
}

/* ------------------------------------------------------------------------ Rempli */

function TitreBloc({ children, nombre }: { children: ReactNode; nombre?: number }) {
  return (
    <div className="flex h-9 items-center gap-2 text-sm text-kumo-subtle">
      <h2 className="m-0 text-sm font-medium text-kumo-subtle">{children}</h2>
      {nombre !== undefined && <span className="chiffres inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-kumo-tint px-1.5 text-xs text-kumo-subtle ring ring-kumo-hairline">{nombre}</span>}
    </div>
  );
}

function Ligne({ href, icone, titre, texte, fin }: { href: string; icone: ReactNode; titre: string; texte: ReactNode; fin?: ReactNode }) {
  return (
    <li className="relative flex h-[62px] items-center gap-3 border-t border-kumo-hairline first:border-t-0">
      {icone}
      <span className="min-w-0 flex-1">
        <a href={href} className="block truncate text-base font-medium text-kumo-default no-underline after:absolute after:inset-x-[-8px] after:inset-y-0 after:rounded-lg hover:underline focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-kumo-brand">{titre}</a>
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
      <a href={href} className="mt-1 inline-flex min-h-8 items-center gap-1 self-start text-sm text-kumo-subtle no-underline hover:text-kumo-default hover:underline">{lienTexte}</a>
    </section>
  );
}

const A_SUIVRE: Partial<Record<EtatAppareil, string>> = {
  echec: "La dernière opération a échoué",
  inconnu: "Résultat à vérifier",
  aInventorier: "Matériel à relever",
  programmee: "Attend d’être démarré",
  installation: "Installation en cours",
  inventaire: "Lecture du matériel",
  effacement: "Effacement des disques",
  diagnostic: "Test des disques",
};
const EN_COURS: EtatAppareil[] = ["installation", "inventaire", "effacement", "diagnostic"];

function Signal({ etat }: { etat: EtatAppareil }) {
  return (
    <Cadre>
      {EN_COURS.includes(etat)
        ? <Loader size={16} aria-label="En cours" />
        : <span role="img" aria-label={etat === "echec" ? "Échec" : "En attente"} className={cn("size-2.5 rounded-full", etat === "echec" ? "bg-kumo-danger" : "bg-kumo-warning")} />}
    </Cadre>
  );
}

function AccueilRempli({ accueil, parc, recentes }: { accueil: DonneesAccueil; parc: ListeAppareils | undefined; recentes: Activite[] }) {
  const moi = useMoi();
  const liste: AppareilListe[] = parc?.devices ?? [];
  const prets = liste.filter((a) => a.display_state === "pret");
  const suivre = liste.filter((a) => A_SUIVRE[a.display_state]);
  const finies = recentes.filter((o) => o.outcome === "success" || o.outcome === "failed").slice(0, 4);

  return (
    <Page className="max-w-[1024px] pt-10 md:pt-16">
      <div className="flex flex-col items-center text-center">
        <Temoin accueil={accueil} />
        <h1 className="mt-5 mb-0 font-heading text-[32px] leading-[1.15] font-semibold tracking-[-0.025em] text-balance text-kumo-default md:text-[40px]">Quel appareil <span className="whitespace-nowrap">voulez-vous</span> installer ?</h1>
        <p className="mt-3 mb-0 max-w-[600px] text-lg text-balance text-kumo-subtle">Choisissez un appareil, puis le système à lui donner. TWT Deploy s’occupe du reste, par le réseau.</p>
        <div className="double-bordure mt-8 w-full max-w-[640px]">
          <button type="button" onClick={ouvrirRecherche} className="flex h-12 w-full cursor-pointer items-center gap-3 rounded-[10px] bg-kumo-base px-4 text-left text-base text-kumo-subtle ring ring-kumo-line hover:ring-kumo-fill focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
            <MagnifyingGlassIcon size={18} />
            <span className="min-w-0 flex-1 truncate">Rechercher un appareil, un système, un réglage…</span>
            <span className="flex gap-1 max-sm:hidden"><Touche>⌘</Touche><Touche>K</Touche></span>
          </button>
        </div>
      </div>

      <Alertes accueil={accueil} />

      <div className="mt-12 grid gap-x-10 gap-y-8 md:grid-cols-2 lg:grid-cols-3">
        {parc && (
          <>
            <Colonne titre="Prêts à installer" nombre={parc.counts.ready} href={lien("/appareils?etat=prets")} lienTexte="Voir les appareils prêts" vide="Aucun appareil prêt. Démarrez-en un par le réseau : il apparaîtra ici.">
              {prets.slice(0, 4).map((a) => {
                const Icone = iconeAppareil(a);
                return (
                  <Ligne key={a.id} href={lien(`/appareils/${a.id}`)} icone={<Cadre><Icone size={18} /></Cadre>} titre={nomAppareil(a)} texte={<span className="donnee">{a.ip ?? a.mac}</span>}
                    fin={estInstallable(a) && peut(moi, "deployments.write")
                      ? <LinkButton href={lien(`/appareils/${a.id}/installer`)} size="sm" variant="secondary" className="relative z-1" aria-label={`Installer ${nomAppareil(a)}`}>Installer</LinkButton>
                      : undefined} />
                );
              })}
            </Colonne>
            <Colonne titre="À suivre" nombre={parc.counts.attention + parc.counts.running} href={lien("/activite")} lienTexte="Voir toute l’activité" vide="Aucune installation en cours, aucun échec.">
              {suivre.slice(0, 4).map((a) => {
                const suivi = peut(moi, "activity.read") ? suiviDe(a) : undefined;
                return <Ligne key={a.id} href={lien(`/appareils/${a.id}${suivi ? `/${suivi.vers}` : ""}`)} icone={<Signal etat={a.display_state} />} titre={nomAppareil(a)} texte={A_SUIVRE[a.display_state]} />;
              })}
            </Colonne>
          </>
        )}
        {accueil.images && (
          <Colonne titre="Systèmes disponibles" nombre={accueil.images.filter((i) => i.tone === "success").length} href={lien("/systemes/catalogue")} lienTexte="Télécharger un autre système" vide="Aucun système. Téléchargez-en un depuis le catalogue.">
            {accueil.images.slice(0, 4).map((i) => (
              <Ligne key={`${i.family} ${i.version} ${i.arch}`} href={lien("/systemes")} icone={<Cadre><LogoFamille id={i.family} taille={20} /></Cadre>} titre={i.name} texte={i.tone === "success" ? `${i.version} · ${i.arch}` : i.status} />
            ))}
          </Colonne>
        )}
      </div>

      {finies.length > 0 && (
        <section className="mt-12">
          <TitreBloc>Activité récente</TitreBloc>
          <ul className="m-0 mt-1 list-none overflow-hidden rounded-xl bg-kumo-base p-0 ring ring-kumo-hairline">
            {finies.map((o) => (
              <li key={`${o.source} ${o.id}`} className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                <span className="min-w-0 flex-1 basis-64">
                  <span className="text-base text-kumo-default">{GENRES[o.kind]}</span>
                  <span className="text-base text-kumo-subtle">, {o.device.name}</span>
                </span>
                <BadgeIssue issue={o.outcome} />
                <span className="w-28 text-sm text-kumo-subtle sm:text-right">{o.updated_at && depuis(o.updated_at)}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
      {accueil.network && <Reseaux network={accueil.network} />}
    </Page>
  );
}

function Reseaux({ network }: { network: NonNullable<DonneesAccueil["network"]> }) {
  return (
    <section className="mt-12">
      <TitreBloc>Réseaux écoutés</TitreBloc>
      <p className="mt-0 mb-2 text-sm text-pretty text-kumo-subtle"><span className="text-kumo-default">{network.role}.</span> {network.role_details}</p>
      <ul className="m-0 list-none overflow-hidden rounded-xl bg-kumo-base p-0 ring ring-kumo-hairline">
        {network.networks.map((n) => (
          <li key={n.interface} className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
            <span className="min-w-0 flex-1 basis-64 text-base text-kumo-default">{n.interface} <span className="donnee text-kumo-subtle">{n.address} · {n.subnet}</span></span>
            <span className={cn("text-sm", n.tone === "failed" ? "text-kumo-danger" : "text-kumo-subtle")}>{n.status}</span>
          </li>
        ))}
        {network.networks.length === 0 && <li className="px-4 py-3 text-base text-kumo-subtle">Aucune interface n’est configurée.</li>}
      </ul>
    </section>
  );
}

/* -------------------------------------------------------------------------- Vide */

type EtatEtape = "faite" | "encours" | "echec" | "plus-tard";
const PASTILLES: Record<EtatEtape, string> = {
  faite: "bg-kumo-success-tint text-kumo-success",
  encours: "",
  echec: "bg-kumo-danger-tint text-kumo-danger",
  "plus-tard": "bg-kumo-tint text-kumo-subtle ring ring-kumo-hairline",
};

function EtapeAccueil({ etat, numero, titre, children, action }: { etat?: EtatEtape | undefined; numero: number; titre: string; children: ReactNode; action?: ReactNode }) {
  return (
    <li aria-current={etat === "encours" ? "step" : undefined} className="flex gap-4 border-t border-kumo-hairline px-5 py-5 first:border-t-0">
      <span className={cn("chiffres mt-px inline-flex size-6 shrink-0 items-center justify-center rounded-full text-xs font-medium", etat ? PASTILLES[etat] : "bg-kumo-contrast text-kumo-inverse")}>
        {etat === "faite" ? <CheckIcon size={13} weight="bold" aria-label="Fait" /> : etat === "encours" ? <Loader size={18} aria-label="En cours" /> : etat === "echec" ? <WarningIcon size={13} weight="bold" aria-label="Échec" /> : numero}
      </span>
      <div className="min-w-0 flex-1">
        <h2 className={cn("m-0 text-lg leading-6 font-medium", etat === "faite" || etat === "plus-tard" ? "text-kumo-subtle" : "text-kumo-default")}>{titre}</h2>
        <div className="mt-0.5 text-base text-pretty text-kumo-subtle">{children}</div>
        {action && <div className="mt-3 sm:hidden">{action}</div>}
      </div>
      {action && <div className="shrink-0 max-sm:hidden">{action}</div>}
    </li>
  );
}

type Arrivee = "coupe" | NonNullable<NonNullable<DonneesAccueil["network"]>["preparation"]>;

/** Juste après l’assistant. Le réseau actif, l’accueil habituel prend le relais. */
export function arriveeDe(network: DonneesAccueil["network"]): Arrivee | undefined {
  return network?.preparation ?? (network?.active === false ? "coupe" : undefined);
}

/** La première ouverture : ce que le serveur finit seul, ce qu’il reste à faire. */
function AccueilArrivee({ accueil, arrivee }: { accueil: DonneesAccueil; arrivee: Arrivee }) {
  const { worker, images } = accueil;
  const coupe = arrivee === "coupe";
  const echec = !coupe && arrivee.failed;
  const image = images?.find((i) => i.tone === "success");
  return (
    <Page className="max-w-[784px] pt-10 md:pt-16">
      <div className="flex flex-col items-center text-center">
        <Temoin accueil={accueil} />
        <h1 className="mt-5 mb-0 font-heading text-[32px] leading-[1.15] font-semibold tracking-[-0.025em] text-balance text-kumo-default md:text-[40px]">{coupe ? "La console est à vous" : "Bientôt votre premier appareil"}</h1>
        <p className="mt-3 mb-0 max-w-[600px] text-lg text-balance text-kumo-subtle">
          {coupe ? "Votre réseau n’a pas changé. Regardez autour de vous, puis suivez ces étapes quand vous voudrez installer un appareil."
            : echec ? "Une étape s’est arrêtée. Rien n’est perdu, et votre réseau n’a pas changé."
            : "Pendant que le serveur finit de se préparer, choisissez le système à installer."}
        </p>
      </div>
      {worker && <Banner className="mt-8" variant={worker.kind === "silent" ? "error" : "alert"} title={worker.title} description={worker.text} />}
      <div className="double-bordure mt-10">
        <ol className="m-0 list-none overflow-hidden rounded-[10px] bg-kumo-base p-0 ring ring-kumo-line">
          {coupe ? (
            <EtapeAccueil numero={1} titre="Activez le démarrage par le réseau" action={<LinkButton href={lien("/reglages/demarrage-reseau")} variant="secondary" size="sm">Activer…</LinkButton>}>
              C’est lui qui permet aux appareils de trouver TWT Deploy.
            </EtapeAccueil>
          ) : echec ? (
            <EtapeAccueil etat="echec" numero={1} titre={arrivee.step === "alpine" ? "Alpine Linux n’a pas pu être téléchargé" : "Le réseau n’a pas pu être activé"}
              action={<LinkButton href={lien(arrivee.job ? `/activite/serveur/${arrivee.job}` : "/reglages/demarrage-reseau")} variant="primary" size="sm">{arrivee.step === "alpine" ? "Voir le téléchargement" : "Voir l’activation"}</LinkButton>}>
              {arrivee.step === "alpine" ? "Ce petit système identifie vos appareils ; sans lui, le réseau reste désactivé. Vérifiez l’accès à Internet du serveur, puis relancez." : "La cause est dans le journal de cette opération. Corrigez-la, puis relancez."}
            </EtapeAccueil>
          ) : (
            <EtapeAccueil etat="encours" numero={1} titre="Le serveur se prépare">
              {arrivee.step === "alpine" ? "Il télécharge Alpine Linux, le petit système qui identifie vos appareils, puis active le réseau tout seul." : "Alpine Linux est prêt. Le réseau s’active."}
              {arrivee.progress !== null && <Meter label="Téléchargement" value={arrivee.progress} customValue={`${arrivee.progress} %`} className="mt-4 w-full" indicatorClassName="bg-kumo-contrast bg-none" />}
            </EtapeAccueil>
          )}
          {images && (
            <EtapeAccueil etat={image ? "faite" : coupe ? "plus-tard" : undefined} numero={2} titre={image ? "Un système est prêt à installer" : "Choisissez un système à installer"}
              action={<LinkButton href={lien("/systemes/catalogue")} variant={image || coupe || echec ? "secondary" : "primary"} size="sm">{image ? "En ajouter" : "Ouvrir le catalogue"}</LinkButton>}>
              {image ? `${image.name} ${image.version} est sur ce serveur.` : "Debian, Ubuntu, Windows et d’autres. Il sera gardé sur ce serveur."}
            </EtapeAccueil>
          )}
          <EtapeAccueil etat="plus-tard" numero={3} titre="Démarrez l’appareil par le réseau">Les touches à presser s’afficheront ici dès que tout sera prêt.</EtapeAccueil>
        </ol>
      </div>
    </Page>
  );
}

function AccueilVide({ accueil }: { accueil: DonneesAccueil }) {
  const [aide, setAide] = useState(false);
  const { network, images } = accueil;
  const image = images?.find((i) => i.tone === "success");
  return (
    <Page className="max-w-[784px] pt-10 md:pt-16">
      <div className="flex flex-col items-center text-center">
        <Temoin accueil={accueil} />
        <h1 className="mt-5 mb-0 font-heading text-[32px] leading-[1.15] font-semibold tracking-[-0.025em] text-balance text-kumo-default md:text-[40px]">Démarrez votre premier appareil par le réseau</h1>
        <p className="mt-3 mb-0 max-w-[600px] text-lg text-balance text-kumo-subtle">TWT Deploy installe un système sur un ordinateur sans clé USB.</p>
      </div>

      <Alertes accueil={accueil} />

      <div className="double-bordure mt-10">
        <ol className="m-0 list-none overflow-hidden rounded-[10px] bg-kumo-base p-0 ring ring-kumo-line">
          {network && (
            <EtapeAccueil etat={network.ready ? "faite" : undefined} numero={1} titre={network.ready ? "Le serveur répond sur le réseau" : "Le serveur ne répond pas encore sur le réseau"}
              action={<LinkButton href={lien("/reglages/demarrage-reseau")} variant="ghost" size="sm">Régler</LinkButton>}>
              {network.networks.length ? network.networks.map((n) => `${n.status} sur ${n.address}`).join(". ") : "Aucune interface n’est configurée."}
            </EtapeAccueil>
          )}
          {images && (
            <EtapeAccueil etat={image ? "faite" : undefined} numero={2} titre={image ? "Un système est prêt à installer" : "Téléchargez un système"}
              action={<LinkButton href={lien("/systemes/catalogue")} variant="ghost" size="sm">En ajouter</LinkButton>}>
              {image ? `${image.name} ${image.version} est sur ce serveur.` : "Choisissez-en un dans le catalogue."}
            </EtapeAccueil>
          )}
          <EtapeAccueil numero={3} titre="Démarrez l’appareil à installer">
            Branchez-le par câble au même réseau que ce serveur, puis allumez-le en appuyant plusieurs fois sur la touche de sa marque. Dans le menu qui s’affiche, choisissez « Network Boot », « PXE » ou « LAN ».
            <div className="mt-4 rounded-lg p-4 ring ring-kumo-hairline"><TouchesMarques /></div>
          </EtapeAccueil>
          <li className="flex items-center gap-3 border-t border-kumo-hairline bg-kumo-elevated px-5 py-3.5">
            <Loader size={16} aria-hidden="true" />
            <span className="min-w-0 flex-1 text-base text-kumo-default" role="status">En attente d’un appareil. Cette page se met à jour seule.</span>
          </li>
        </ol>
      </div>

      <div className="mt-5 px-1">
        <Collapsible.Root open={aide} onOpenChange={setAide}>
          <Collapsible.Trigger render={<button type="button" className="inline-flex h-8 cursor-pointer items-center gap-1.5 px-2.5 text-sm font-medium text-kumo-default hover:underline"><CaretRightIcon size={14} className={cn("transition-transform duration-200", aide && "rotate-90")} />L’appareil n’apparaît pas ?</button>} />
          <Collapsible.Panel>
            <ul className="mt-2 mb-0 flex list-none flex-col gap-3 pl-8 text-base text-pretty text-kumo-subtle">
              <li><strong className="font-medium text-kumo-default">Il démarre sur son disque.</strong> Recommencez en appuyant sur la touche dès l’allumage. Certains modèles demandent d’activer « Network Boot » dans les réglages du BIOS.</li>
              <li><strong className="font-medium text-kumo-default">Il ne trouve pas de serveur.</strong> Vérifiez le câble, et que l’appareil est branché au même réseau que ce serveur, sans passer par le Wi-Fi.</li>
            </ul>
          </Collapsible.Panel>
        </Collapsible.Root>
        <a href={lien("/appareils?ajouter=1")} className="mt-1 inline-flex h-8 items-center gap-1.5 px-2.5 text-sm font-medium text-kumo-default no-underline hover:underline">Déclarer un appareil à l’avance avec son adresse MAC</a>
      </div>
    </Page>
  );
}
