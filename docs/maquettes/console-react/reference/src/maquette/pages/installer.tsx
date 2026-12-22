import { Banner, Button, Checkbox, Collapsible, Input, InputArea, LinkButton, Radio, Select, SensitiveInput, cn } from "@cloudflare/kumo";
import { ArrowLeftIcon, CaretRightIcon, CheckIcon, HardDriveIcon, ProhibitIcon, WarningIcon, WarningOctagonIcon, XIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import marque from "../assets/marque.svg";
import { Cadre, LogoFamille, iconeAppareil } from "../composants.tsx";
import { famille, serieImage, type Appareil, type Disque, type Image, type Installation, type Modele } from "../donnees.ts";
import { annoncer, nomAppareil, nomImage, programmer, refaireInventaire, useMaquette, type Operation } from "../magasin.ts";
import { aller, lien, useRoute } from "../route.ts";
import { NOM_VALIDE } from "./appareils.tsx";

type EtapeId = "systeme" | "disque" | "reglages" | "verification";
const ETAPES_INSTALLATION: { id: EtapeId; titre: string }[] = [
  { id: "systeme", titre: "Système" },
  { id: "disque", titre: "Disque" },
  { id: "reglages", titre: "Nom et réglages" },
  { id: "verification", titre: "Vérification" },
];

interface Reglages {
  nom: string;
  modeleId: string;
  compte: string;
  motDePasse: string;
  courriel: string;
  windows: "auto" | "assistant";
  motDePasse2: string;
  reseau: "modele" | "dhcp" | "reservation" | "fixe";
  /** La version de Debian du modèle n’a plus d’image : accord pour en prendre une autre. */
  autreImage: boolean;
  ansible: "modele" | "sans" | "choisi";
  playbook: string;
  variables: string;
  cle: string;
  ip: string;
  prefixe: string;
  passerelle: string;
  dns: string;
  langue: string;
}

/* ----------------------------------------------------------------- Mise en page */

/** Plein écran, trois colonnes : le sujet, le choix du moment, l'avancement. */
function Cadrage({ titre, sousTitre, etapes, pied, children, fermer }: { titre: string; sousTitre?: ReactNode; etapes?: ReactNode; pied?: ReactNode; children: ReactNode; fermer: string }) {
  return (
    <div className="flex h-dvh flex-col overflow-x-clip overflow-y-auto bg-kumo-canvas" id="contenu">
      <header className="relative z-1 flex h-[58px] shrink-0 items-center justify-between px-4 md:px-7">
        <a href={lien("/")} className="flex items-center gap-2.5 rounded-lg text-kumo-default no-underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
          <img src={marque} alt="" className="size-6" />
          <span className="text-[15px] font-semibold tracking-[-0.01em]">PXE Tools</span>
        </a>
        <LinkButton href={lien(fermer)} variant="ghost" shape="square" aria-label="Quitter l’installation"><XIcon size={18} /></LinkButton>
      </header>
      <main className="relative mx-auto grid w-full max-w-[1440px] flex-1 content-start gap-x-14 px-4 pt-4 pb-16 lg:grid-cols-[1fr_540px_1fr] lg:px-7 lg:pt-[58px]">
        <Guides />
        <div className="relative pb-5 lg:pt-7 lg:pb-0 lg:text-right">
          <h1 className="m-0 text-base font-medium text-kumo-default">{titre}</h1>
          {sousTitre && <div className="mt-0.5 text-sm text-kumo-subtle">{sousTitre}</div>}
        </div>
        <div className="relative min-w-0 lg:pt-7">
          {children}
          {pied && <div className="mt-5 px-2 text-center text-sm text-pretty text-kumo-subtle">{pied}</div>}
        </div>
        <div className="relative max-lg:order-first max-lg:pb-3 lg:pt-7">{etapes}</div>
      </main>
    </div>
  );
}

/** Filets de guidage et petits carrés aux croisements. */
function Guides() {
  const carre = "absolute size-2 rounded-[2px] bg-kumo-canvas ring ring-kumo-line";
  return (
    <div aria-hidden="true" className="pointer-events-none absolute inset-0 max-lg:hidden">
      <div className="absolute top-[58px] left-[-100vw] h-px w-[300vw] border-t border-dashed border-kumo-line" />
      <div className="absolute top-[-58px] left-[calc(50%-298px)] h-[max(100%,100dvh)] border-l border-dashed border-kumo-line" />
      <div className="absolute top-[-58px] left-[calc(50%+298px)] h-[max(100%,100dvh)] border-l border-dashed border-kumo-line" />
      <span className={cn(carre, "top-[54px] left-[calc(50%-302px)]")} />
      <span className={cn(carre, "top-[54px] left-[calc(50%+294px)]")} />
    </div>
  );
}

function CarteChoix({ titre, texte, children }: { titre: string; texte?: ReactNode; children: ReactNode }) {
  const reference = useRef<HTMLHeadingElement>(null);
  useEffect(() => { reference.current?.focus({ preventScroll: true }); }, [titre]);
  return (
    <section className="rounded-2xl bg-kumo-base p-5 ring ring-kumo-line sm:p-7">
      <h2 ref={reference} tabIndex={-1} className="m-0 text-lg leading-6 font-semibold text-kumo-default outline-none">{titre}</h2>
      {texte && <p className="mt-1 mb-0 text-base text-pretty text-kumo-subtle">{texte}</p>}
      <div className="mt-6">{children}</div>
    </section>
  );
}

function Choix({ icone, titre, texte, fin, choisi, refuse, surClic }: { icone: ReactNode; titre: ReactNode; texte?: ReactNode; fin?: ReactNode; choisi?: boolean; refuse?: boolean; surClic: () => void }) {
  return (
    <li>
      <button
        type="button"
        disabled={refuse}
        aria-current={choisi ? "true" : undefined}
        onClick={surClic}
        className={cn(
          "group flex w-full items-center gap-3.5 rounded-xl px-3.5 py-3 text-left ring transition-colors focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none",
          refuse ? "cursor-not-allowed bg-kumo-canvas ring-kumo-hairline" : "cursor-pointer bg-kumo-base ring-kumo-line hover:bg-kumo-tint",
          choisi && "ring-2 ring-kumo-contrast",
        )}
      >
        <span className={cn(refuse && "opacity-45 grayscale")}>{icone}</span>
        <span className="min-w-0 flex-1">
          <span className={cn("block text-base font-medium", refuse ? "text-kumo-subtle" : "text-kumo-default")}>{titre}</span>
          {texte && <span className="mt-0.5 block text-sm text-pretty text-kumo-subtle">{texte}</span>}
        </span>
        {fin ?? (refuse ? <ProhibitIcon size={16} className="shrink-0 text-kumo-subtle" /> : <CaretRightIcon size={14} className="shrink-0 text-kumo-subtle transition-transform group-hover:translate-x-0.5" />)}
      </button>
    </li>
  );
}

function Repere({ etape, valeurs, revenir }: { etape: number; valeurs: (string | undefined)[]; revenir: (id: EtapeId) => void }) {
  return (
    <>
      <p className="m-0 text-sm text-kumo-subtle lg:hidden">Étape {etape + 1} sur {ETAPES_INSTALLATION.length}</p>
      <ol aria-label="Étapes" className="m-0 hidden list-none flex-col gap-3.5 p-0 text-sm lg:flex">
        {ETAPES_INSTALLATION.map((e, i) => {
          const faite = i < etape;
          const contenu = (
            <>
              <span className="mt-[5px] flex size-2.5 shrink-0 items-center justify-center">
                {faite ? <CheckIcon size={12} weight="bold" className="text-kumo-subtle" /> : <span className={cn("size-1.5 rounded-full", i === etape ? "bg-kumo-contrast" : "bg-kumo-fill")} />}
              </span>
              <span className="min-w-0">
                <span className={cn("block leading-5", i === etape ? "font-medium text-kumo-default" : "text-kumo-subtle", faite && "group-hover:underline")}>{e.titre}</span>
                {faite && valeurs[i] && <span className="block text-kumo-default">{valeurs[i]}</span>}
              </span>
            </>
          );
          return (
            <li key={e.id} aria-current={i === etape ? "step" : undefined}>
              {faite ? (
                <button type="button" onClick={() => revenir(e.id)} className="group flex cursor-pointer gap-2.5 rounded text-left focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{contenu}</button>
              ) : (
                <span className="flex gap-2.5">{contenu}</span>
              )}
            </li>
          );
        })}
      </ol>
    </>
  );
}

/* -------------------------------------------------------------- Choix de l'appareil */

export function ChoisirAppareil() {
  const { appareils, images } = useMaquette();
  const { parametres } = useRoute();
  const voulu = images.find((i) => i.id === parametres.get("systeme"));
  const prets = appareils.filter((a) => a.etat === "pret");
  const installes = appareils.filter((a) => a.etat === "installe");
  return (
    <Cadrage titre="Installer un système" sousTitre={voulu && nomImage(voulu)} fermer={voulu ? "/systemes" : "/"} pied={<>L’appareil n’est pas là ? Démarrez-le par le réseau, ou <a href={lien("/appareils?ajouter=1")} className="font-medium text-kumo-default underline">déclarez-le à l’avance</a>.</>}>
      <CarteChoix titre="Quel appareil ?" texte={prets.length > 0 ? "Ces appareils ont démarré par le réseau et attendent un système." : "Aucun appareil n’attend de système pour le moment."}>
        <ul className="m-0 flex list-none flex-col gap-2 p-0">
          {prets.map((a) => <LigneAppareil key={a.id} a={a} image={voulu} />)}
        </ul>
        {installes.length > 0 && (
          <>
            <h3 className="mt-6 mb-2 text-sm font-medium text-kumo-subtle">Déjà installés : leur disque sera effacé</h3>
            <ul className="m-0 flex list-none flex-col gap-2 p-0">
              {installes.map((a) => <LigneAppareil key={a.id} a={a} image={voulu} />)}
            </ul>
          </>
        )}
      </CarteChoix>
    </Cadrage>
  );
}

/** Le serveur n’a qu’une affectation Windows à la fois : nom de l’appareil qui la perdra. */
function useWindowsPrevu(): string | undefined {
  const { appareils, installations } = useMaquette();
  // Une installation déjà commencée continue sur son appareil : seule celle qui attend est remplacée.
  const tient = (i: Installation | undefined) => i && i.imageId.startsWith("windows") && i.phase === "attente";
  const a = appareils.find((x) => tient(installations[x.id]));
  return a && nomAppareil(a);
}

function LigneAppareil({ a, image }: { a: Appareil; image: Image | undefined }) {
  const Icone = iconeAppareil(a);
  const refus = image && refusImage(a, image);
  return (
    <Choix
      icone={<Cadre><Icone size={18} /></Cadre>}
      titre={nomAppareil(a)}
      refuse={Boolean(refus)}
      texte={refus ?? <>{a.nom ? `${a.marque} ${a.modele}, ` : ""}<span className="donnee">{a.ip}</span>, vu {a.vu}</>}
      surClic={() => aller(`/appareils/${a.id}/installer${image ? `?systeme=${image.id}` : ""}`)}
    />
  );
}

/* --------------------------------------------------------------------- Installation */

/** Pourquoi le moteur refuserait l'installation, et quoi faire. */
function blocage(a: Appareil): { titre: string; texte: string; action?: { libelle: string; faire: () => void } } | null {
  const inventorier = { libelle: "Refaire l’inventaire", faire: () => { refaireInventaire(a.id); annoncer("Inventaire demandé", nomAppareil(a), "info"); } };
  if (a.secours) return { titre: "Quittez d’abord le mode récupération", texte: "Tant que l’appareil est dans ce mode, rien ne peut être installé.", action: { libelle: "Ouvrir la fiche", faire: () => aller(`/appareils/${a.id}`) } };
  switch (a.etat) {
    case "echec":
      return { titre: "Refaites d’abord l’inventaire", texte: "La dernière opération a échoué. Refaites l’inventaire pour débloquer l’appareil : il n’efface rien.", action: inventorier };
    case "aInventorier":
      return { titre: "Refaites d’abord l’inventaire", texte: "Cet appareil a été vu sur le réseau, mais PXE Tools ne connaît pas encore ses disques.", action: inventorier };
    case "effacement":
      return { titre: "Un effacement est en cours", texte: "L’installation sera possible quand il sera terminé." };
    case "inventaire":
      return { titre: "PXE Tools lit encore le matériel", texte: "S’il n’a pas redémarré tout seul, redémarrez-le à la main. La lecture prend ensuite une à deux minutes ; l’installation sera alors possible ici, sans rien recharger." };
    case "inconnu":
      return { titre: "Indiquez d’abord comment la dernière installation s’est terminée", texte: "Son suivi a été clôturé avant la fin. Sa fiche permet de dire s’il est installé ou s’il faut recommencer.", action: { libelle: "Ouvrir la fiche", faire: () => aller(`/appareils/${a.id}`) } };
    case "attendu":
      return { titre: "Cet appareil n’a pas encore démarré par le réseau", texte: "PXE Tools ne connaît pas encore ses disques. Démarrez-le par le réseau, puis revenez ici." };
    case "programmee":
    case "installation":
      return { titre: "Une installation est déjà prévue", texte: "Ouvrez son suivi pour savoir où elle en est, ou pour l’annuler si elle n’a pas commencé.", action: { libelle: "Ouvrir le suivi", faire: () => aller(`/appareils/${a.id}/suivi`) } };
    default:
      return null;
  }
}

const refusImage = (a: Appareil, i: Image): string | undefined => {
  if (a.etat === "diagnostic" && i.famille !== "debian") return "Pendant un test de disque, seul Debian peut être préparé.";
  if (i.etat === "telechargement") return `Téléchargement en cours : ${i.progres} %`;
  if (i.etat === "attente") return "Téléchargement en attente.";
  if (i.etat !== "prete") return "Cette image n’est pas utilisable.";
  if (famille(i.famille).uefi && a.micrologiciel !== "UEFI") return "Demande un démarrage UEFI, que cet appareil n’a pas.";
  return undefined;
};

export function Installer({ appareil: a }: { appareil: Appareil }) {
  const { images, modeles } = useMaquette();
  const { parametres } = useRoute();
  const windowsPrevu = useWindowsPrevu();
  const voulu = images.find((i) => i.id === parametres.get("systeme"));
  const depart = voulu && !refusImage(a, voulu) ? voulu : null;
  const [etape, setEtape] = useState<EtapeId>(depart ? "disque" : "systeme");
  const [image, setImage] = useState<Image | null>(depart);
  const [disque, setDisque] = useState<Disque | null>(null);
  const [reglages, setReglages] = useState<Reglages>({
    nom: a.nom ?? "", modeleId: "standard", compte: "admin", motDePasse: "", motDePasse2: "", courriel: "", windows: "auto", reseau: "modele", ip: "", prefixe: "24", passerelle: "", dns: "192.0.2.1", langue: "",
    autreImage: false, ansible: "modele", playbook: "poste.yml", variables: "", cle: "",
  });
  const [surMesure, setSurMesure] = useState(false);
  const [perime, setPerime] = useState(false);
  const { montrer, operations } = useMaquette();
  const test = a.etat === "diagnostic" ? operations[a.id] : undefined;
  const index = ETAPES_INSTALLATION.findIndex((e) => e.id === etape);
  const obstacle = blocage(a);
  // Debian et Windows lient le modèle à une série.
  const serie = image && serieImage(image);
  const sansImage = (m: Modele) => image?.famille === "debian" && !images.some((i) => i.etat === "prete" && serieImage(i) === m.version);
  const compatibles = modeles.filter((m) => m.famille === image?.famille && (!serie || m.version === serie || sansImage(m)));
  const sursMesure = compatibles.filter((m) => m.surMesure);
  const famillesModeles = surMesure ? sursMesure : compatibles.filter((m) => !m.surMesure);
  const modele = famillesModeles.find((m) => m.id === reglages.modeleId) ?? (image?.famille === "debian" || image?.famille === "windows" ? famillesModeles[0] : undefined);

  useEffect(() => { document.getElementById("contenu")?.scrollTo({ top: 0 }); }, [etape]);

  const sujet = a.nom ? <>{a.nom}<br />{a.marque} {a.modele}</> : nomAppareil(a);

  if (obstacle)
    return (
      <Cadrage titre="Installer un système" sousTitre={sujet} fermer={`/appareils/${a.id}`}>
        <CarteChoix titre={obstacle.titre} texte={obstacle.texte}>
          <div className="flex flex-wrap gap-2">
            {obstacle.action && <Button variant="primary" onClick={obstacle.action.faire}>{obstacle.action.libelle}</Button>}
            <LinkButton href={lien(`/appareils/${a.id}`)} variant="secondary">Voir la fiche</LinkButton>
          </div>
        </CarteChoix>
      </Cadrage>
    );

  const valeurs = [image ? nomImage(image) : undefined, surMesure ? "Selon le modèle" : disque ? `${disque.taille}, ${disque.type}` : undefined, reglages.nom || undefined];

  return (
    <Cadrage
      titre="Installer un système"
      sousTitre={sujet}
      fermer={`/appareils/${a.id}`}
      etapes={<Repere etape={index} valeurs={valeurs} revenir={setEtape} />}
      pied={
        etape === "systeme" ? <>Seuls les systèmes compatibles avec le processeur de cet appareil sont proposés. Le système voulu n’est pas dans la liste ? <a href={lien("/systemes/catalogue")} className="font-medium text-kumo-default underline">Ouvrir le catalogue</a></>
          : etape === "verification" ? "Vous pourrez encore annuler tant que l’appareil n’a pas redémarré."
          : etape === "disque" ? "Rien n’est effacé avant la dernière étape." : undefined
      }
    >
      {etape === "systeme" && (
        <CarteChoix titre="Quel système installer ?" texte="Dans le doute, prenez Debian : il fonctionne sur tous les appareils.">
          {test && <Banner className="mb-4" title="Un test de disque est en cours" description="Vous pouvez préparer Debian dès maintenant : il s’installera après le test, si le disque est sain." />}
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {images.map((i) => {
              const refus = refusImage(a, i);
              return (
                <Choix
                  key={i.id} refuse={Boolean(refus)} choisi={image?.id === i.id}
                  icone={<Cadre><LogoFamille id={i.famille} taille={20} /></Cadre>} titre={nomImage(i)} texte={refus ?? famille(i.famille).usage}
                  surClic={() => { setImage(i); setSurMesure(false); setEtape("disque"); }}
                />
              );
            })}
          </ul>
        </CarteChoix>
      )}

      {etape === "disque" && (
        <CarteChoix titre="Sur quel disque ?" texte={a.disques.length > 1 ? "Le disque choisi sera entièrement effacé. Les autres ne sont pas concernés." : "C’est le seul disque de l’appareil. Il sera entièrement effacé."}>
          {perime && <Banner className="mb-4" variant="alert" title="Rien n’a été programmé" description="Le modèle, l’image ou l’inventaire a changé depuis la vérification. Choisissez de nouveau le disque et vérifiez." />}
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {a.disques.map((d) => (
              <Choix
                key={d.id} choisi={!surMesure && disque?.id === d.id} refuse={(image?.famille !== "debian" && !d.serie) || horsTest(test, d)}
                icone={<Cadre><HardDriveIcon size={18} /></Cadre>}
                titre={<>{d.taille} <span className="font-normal text-kumo-subtle">{d.type}</span></>}
                texte={<>
                  <span className="block">{d.modele} · <span className="donnee">{d.chemin}</span></span>
                  <span className={cn("mt-1 block", d.contenu ? "font-medium text-kumo-default" : "text-kumo-subtle")}>{d.contenu ? `Contient : ${d.contenu}` : "Vide : aucun fichier détecté"}</span>
                  {image?.famille !== "debian" && !d.serie && <span className="mt-1 block">Sans numéro de série : impossible avec ce système.</span>}
                  {horsTest(test, d) && <span className="mt-1 block">Le test en cours ne couvre pas ce disque.</span>}
                  {d.sante === "a-surveiller" && <span className="mt-1 flex items-center gap-1.5 text-kumo-warning"><WarningIcon size={14} weight="fill" />Disque fatigué : choisissez-en un autre si possible</span>}
                </>}
                surClic={() => { setDisque(d); setSurMesure(false); setPerime(false); setEtape("reglages"); }}
              />
            ))}
          </ul>
          {sursMesure.length > 0 && !test && (
            <button type="button" onClick={() => { setSurMesure(true); setEtape("reglages"); setReglages((r) => ({ ...r, modeleId: sursMesure[0]!.id })); }}
              className="mt-4 cursor-pointer rounded text-left text-sm text-kumo-subtle underline underline-offset-3 hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
              Plusieurs disques, RAID ou partitions sur mesure
            </button>
          )}
          <Retour vers={() => setEtape("systeme")} />
        </CarteChoix>
      )}

      {etape === "reglages" && image && (
        <EtapeReglages a={a} image={image} modeles={famillesModeles} modele={modele} surMesure={surMesure} dhcp={montrer.includes("dhcp")} ansible={montrer.includes("ansible")} reglages={reglages} changer={(c) => setReglages((r) => ({ ...r, ...c }))} suite={() => setEtape("verification")} retour={() => setEtape("disque")} />
      )}

      {etape === "verification" && image && (surMesure || disque) && (
        <EtapeVerification
          a={a} image={image} disque={surMesure ? null : disque} reglages={reglages} modele={modele} windowsPrevu={windowsPrevu} test={test !== undefined} retour={() => setEtape("reglages")}
          lancer={() => {
            // La maquette montre une fois le refus du serveur quand quelque chose a changé depuis la vérification.
            if (montrer.includes("changement") && !perime) {
              setPerime(true);
              setEtape("disque");
              return;
            }
            programmer(a.id, {
              imageId: image.id, modeleId: modele?.id ?? null, disqueId: (disque ?? a.disques[0]!).id, nom: reglages.nom,
              reseau: libelleReseau(reglages, image), compte: compteFinal(image, reglages, modele),
            });
            aller(`/appareils/${a.id}/suivi`);
            annoncer("Installation programmée", test ? "Elle attend la fin du test des disques." : "Il ne reste qu’à démarrer l’appareil.");
          }}
        />
      )}
    </Cadrage>
  );
}

const estServeur = (i: Image) => i.famille === "windows" && i.version.startsWith("Server");
/** Pendant un test, seuls les disques testés peuvent recevoir le système. */
const horsTest = (test: Operation | undefined, d: Disque) => test !== undefined && !test.disques.some((x) => x.id === d.id);
// Vide : le compte sera choisi sur l’appareil, dans les écrans de Windows.
const compteFinal = (image: Image, r: Reglages, modele: Modele | undefined) =>
  image.famille === "windows" && !estServeur(image) && r.windows === "assistant" ? ""
    : image.famille === "debian" ? (modele?.compte ?? "") : image.famille === "proxmox" ? "root" : estServeur(image) ? "Administrator"
    : image.famille !== "windows" && modele ? modele.compte : r.compte;
/** Seul Debian laisse choisir l’adresse ; les autres systèmes la demandent au réseau. */
const libelleReseau = (r: Reglages, image: Image) =>
  image.famille !== "debian" ? "Automatique (DHCP)"
    : r.reseau === "fixe" ? `Adresse fixe ${r.ip}/${r.prefixe}` : r.reseau === "reservation" ? `${r.ip}, réservée par PXE Tools` : r.reseau === "modele" ? "Selon le modèle : automatique (DHCP)" : "Automatique (DHCP)";

function Retour({ vers, children }: { vers: () => void; children?: ReactNode }) {
  return (
    <div className="mt-7 flex items-center justify-between gap-3 max-sm:flex-col-reverse max-sm:items-stretch max-sm:[&>*]:w-full max-sm:[&>*]:justify-center">
      <Button type="button" variant="ghost" className="sm:-ml-3" onClick={vers}><ArrowLeftIcon size={16} />Retour</Button>
      {children}
    </div>
  );
}

/* ----------------------------------------------------------------- Nom et réglages */

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;
const DOMAINE = /^(?=.{3,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/i;

const COMPTE_LINUX = /^[a-z_][a-z0-9_-]{0,31}$/;
const objetJson = (texte: string) => {
  try {
    const valeur: unknown = JSON.parse(texte);
    return typeof valeur === "object" && valeur !== null && !Array.isArray(valeur);
  } catch {
    return false;
  }
};
const COMPTE_WINDOWS = /^[A-Za-z0-9._-]{0,19}[A-Za-z0-9_-]$/;
const COMPTES_WINDOWS_RESERVES = ["administrator", "administrateur", "guest", "invité", "defaultaccount", "wdagutilityaccount", "system", "defaultuser0"];
const CLE_PRODUIT = /^([A-Z0-9]{5}-){4}[A-Z0-9]{5}$/i;
const PLAYBOOKS = { "poste.yml": "poste.yml", "serveur.yml": "serveur.yml", "securite.yml": "securite.yml" };
/** Règle de Windows Server : trois sortes de caractères sur quatre, sans le nom du compte intégré. */
const motDePasseServeur = (m: string) =>
  [/\p{Ll}/u, /\p{Lu}/u, /[0-9]/, /[!-/:-@[-`{-~]/].filter((r) => r.test(m)).length >= 3 && !/administrator|administrateur|administrador/i.test(m);
const LANGUES_WINDOWS = {
  "en-US": "Anglais (États-Unis)", "en-GB": "Anglais (Royaume-Uni)", "fr-FR": "Français (France)", "fr-CA": "Français (Canada)", "de-DE": "Allemand (Allemagne)",
  "es-ES": "Espagnol (Espagne)", "it-IT": "Italien (Italie)", "nl-NL": "Néerlandais (Pays-Bas)", "pt-BR": "Portugais (Brésil)", "pt-PT": "Portugais (Portugal)",
};

function EtapeReglages({ a, image, modeles, modele, surMesure, dhcp, ansible, reglages: r, changer, suite, retour }: {
  a: Appareil; image: Image; modeles: Modele[]; modele: Modele | undefined; surMesure: boolean; dhcp: boolean; ansible: boolean;
  reglages: Reglages; changer: (c: Partial<Reglages>) => void; suite: () => void; retour: () => void;
}) {
  const [essaye, setEssaye] = useState(false);
  const [avance, setAvance] = useState(r.reseau === "fixe" || r.reseau === "reservation");
  const [expert, setExpert] = useState(r.ansible !== "modele");
  const debian = image.famille === "debian";
  const windows = image.famille === "windows";
  const proxmox = image.famille === "proxmox";
  const assistant = windows && r.windows === "assistant";
  const serveur = estServeur(image);
  const serie = serieImage(image);
  // Le modèle vise une version de Debian dont aucune image n’est là.
  const autreVersion = debian && modele !== undefined && modele.version !== serie;
  // Hors Debian et Windows, un modèle apporte son compte, son mot de passe et son adresse e-mail.
  const compteDuModele = !debian && !windows && modele !== undefined;
  const demandeCompte = !debian && !assistant && !compteDuModele;
  const confirme = demandeCompte && !windows;

  const erreurs = {
    nom: assistant ? undefined
      : proxmox ? (DOMAINE.test(r.nom) ? undefined : "Proxmox demande un nom complet, avec un point. Exemple : serveur-01.exemple.test")
      : !r.nom ? "Donnez un nom à l’appareil. Exemple : atelier-10"
      : !NOM_VALIDE.test(r.nom) ? "Lettres sans accent, chiffres et tirets seulement. Exemple : atelier-10"
      : windows && r.nom.length > 15 ? "15 caractères au plus pour Windows."
      : windows && !/[a-z]/i.test(r.nom) ? "Au moins une lettre."
      : windows && r.nom.toLowerCase() === r.compte.toLowerCase() ? "Différent du nom du compte." : undefined,
    modele: (debian || windows) && !modele ? `Créez d’abord un modèle pour ${serieImage(image)} dans « Modèles d’installation ».` : undefined,
    compte: !demandeCompte || proxmox || serveur ? undefined
      : windows ? (COMPTES_WINDOWS_RESERVES.includes(r.compte.toLowerCase()) ? "Ce nom est réservé par Windows. Choisissez-en un autre."
        : COMPTE_WINDOWS.test(r.compte) ? undefined : "20 caractères au plus, sans espace ni accent. Exemple : admin")
      : r.compte === "root" ? "« root » est refusé. Choisissez un autre nom."
      : COMPTE_LINUX.test(r.compte) ? undefined : "Minuscules sans accent et chiffres. Exemple : admin",
    motDePasse: !demandeCompte ? undefined
      : serveur ? (r.motDePasse.length >= 8 && r.motDePasse.length <= 127 && motDePasseServeur(r.motDePasse) ? undefined : "8 à 127 caractères, avec trois sortes parmi : minuscules, majuscules, chiffres, signes. Sans le mot « administrateur ».")
      : windows ? (r.motDePasse.length >= 8 && r.motDePasse.length <= 127 ? undefined : "De 8 à 127 caractères.")
      : r.motDePasse.length < 12 || r.motDePasse.length > 128 ? "De 12 à 128 caractères." : undefined,
    motDePasse2: confirme && r.motDePasse2 !== r.motDePasse ? "Les deux mots de passe sont différents." : undefined,
    langue: windows && !assistant && !r.langue ? "Choisissez la langue de votre fichier ISO." : undefined,
    courriel: proxmox && demandeCompte && !/^\S+@\S+\.\S+$/.test(r.courriel) ? "Proxmox y envoie ses alertes. Exemple : admin@exemple.test" : undefined,
    ip: debian && (r.reseau === "fixe" || r.reseau === "reservation") && !IPV4.test(r.ip) ? "Exemple : 192.0.2.40" : undefined,
    autreImage: autreVersion && !r.autreImage ? "Cochez pour continuer." : undefined,
    cle: serveur && r.cle && !CLE_PRODUIT.test(r.cle) ? "Cinq groupes de cinq caractères séparés par des tirets." : undefined,
    variables: r.ansible === "choisi" && r.variables && !objetJson(r.variables) ? "Un objet JSON, par exemple : {\"role\": \"web\"}" : undefined,
    prefixe: debian && r.reseau === "fixe" && !/^([1-9]|[12]\d|3[0-2])$/.test(r.prefixe) ? "De 1 à 32. Le plus courant : 24" : undefined,
    passerelle: debian && r.reseau === "fixe" && r.passerelle && !IPV4.test(r.passerelle) ? "L’adresse de votre routeur. Exemple : 192.0.2.1" : undefined,
    dns: debian && r.reseau === "fixe" && !r.dns.split(" ").filter(Boolean).every((d) => IPV4.test(d)) ? "Des adresses séparées par des espaces." : undefined,
  };
  const montrer = (e: string | undefined) => (essaye && e ? { error: e, "aria-invalid": true } : {});

  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    setEssaye(true);
    if (erreurs.ip || erreurs.prefixe || erreurs.passerelle || erreurs.dns) setAvance(true);
    if (erreurs.variables) setExpert(true);
    if (Object.values(erreurs).some(Boolean)) {
      window.setTimeout(() => document.querySelector<HTMLElement>("form [aria-invalid=true]")?.focus(), 50);
      return;
    }
    suite();
  };

  return (
    <CarteChoix titre="Comment s’appellera-t-il ?" texte={surMesure ? "Ce modèle décide des disques, des partitions et du réseau." : debian ? "Le modèle s’occupe du compte et des logiciels de base." : assistant ? undefined : "Ces informations serviront à vous connecter une fois le système installé."}>
      <form noValidate onSubmit={envoyer} className="flex flex-col gap-5">
        {windows && (
          <Radio.Group legend="Premier démarrage de Windows" value={r.windows} onValueChange={(v) => changer({ windows: v as Reglages["windows"] })}>
            <Radio.Item value="auto" label="Tout préparer : Windows sera prêt à utiliser" />
            <Radio.Item value="assistant" label="Répondre aux questions de Windows sur l’appareil" />
          </Radio.Group>
        )}
        {windows && modele && (
          <Select label="Modèle d’installation" className="w-full" value={modele.id} onValueChange={(v) => changer({ modeleId: String(v) })}
            items={Object.fromEntries(modeles.map((m) => [m.id, m.nom]))} description="Il fixe l’édition de Windows." />
        )}
        {!debian && !windows && modeles.length > 0 && (
          <Select label="Modèle d’installation (facultatif)" className="w-full" value={modele?.id ?? ""} onValueChange={(v) => changer({ modeleId: String(v) })}
            items={{ "": "Aucun modèle", ...Object.fromEntries(modeles.map((m) => [m.id, m.nom])) }}
            {...(modele ? { description: `Le modèle fournit le compte « ${modele.compte} », son mot de passe${proxmox ? " et l’adresse e-mail" : ""}.` } : {})} />
        )}
        {(debian || windows) && !modele && <p className="m-0 text-base text-kumo-danger">{erreurs.modele} <a href={lien("/systemes/modeles")} className="underline">Ouvrir les modèles</a></p>}
        {windows && !assistant && (
          <Select label="Langue de Windows" className="w-full" value={r.langue} onValueChange={(v) => changer({ langue: String(v) })} items={{ "": "Choisir…", ...LANGUES_WINDOWS }}
            {...(essaye && erreurs.langue ? {} : { description: "Choisissez la langue de votre fichier ISO." })} {...montrer(erreurs.langue)} />
        )}
        {!assistant && (
          <Input label="Nom de l’appareil" value={r.nom} onChange={(e) => changer({ nom: e.target.value.trim() })} placeholder={proxmox ? "serveur-01.exemple.test" : "atelier-10"} autoComplete="off" autoCapitalize="none" spellCheck={false}
            {...(essaye && erreurs.nom ? {} : { description: windows ? "Le nom de l’ordinateur dans Windows. La fiche garde son nom." : "Il servira à le reconnaître sur le réseau." })} {...montrer(erreurs.nom)} />
        )}
        {debian && modele && (
          <Select label="Modèle d’installation" className="w-full" value={modele.id} onValueChange={(v) => changer({ modeleId: String(v), autreImage: false })}
            items={Object.fromEntries(modeles.map((m) => [m.id, m.version === serie ? m.nom : `${m.nom} (prévu pour ${m.version})`]))}
            description={`${modele.surMesure?.resume ?? modele.resume} Compte : ${modele.compte}.`} />
        )}
        {autreVersion && (
          <div>
            <Checkbox checked={r.autreImage} onCheckedChange={(v) => changer({ autreImage: Boolean(v) })} label={`Installer ${nomImage(image)} à la place de ${modele.version}, cette fois`} />
            <p className={cn("mt-1 mb-0 text-sm", essaye && erreurs.autreImage ? "text-kumo-danger" : "text-kumo-subtle")}>Aucune image de {modele.version} n’est disponible. Le modèle ne change pas.</p>
          </div>
        )}
        {demandeCompte && (
          <>
            {proxmox ? (
              <Input label="Adresse e-mail" type="email" value={r.courriel} onChange={(e) => changer({ courriel: e.target.value })} placeholder="admin@exemple.test" autoComplete="off" {...montrer(erreurs.courriel)} />
            ) : !serveur && (
              <Input label="Compte à créer" value={r.compte} onChange={(e) => changer({ compte: e.target.value.trim() })} autoComplete="off" autoCapitalize="none" spellCheck={false} {...montrer(erreurs.compte)} />
            )}
            <SensitiveInput label={proxmox ? "Mot de passe du compte root" : serveur ? "Mot de passe du compte Administrator" : "Mot de passe"} value={r.motDePasse} onValueChange={(v) => changer({ motDePasse: v })} autoComplete="new-password"
              {...(essaye && erreurs.motDePasse ? {} : { description: `${serveur ? "8 caractères au minimum, de trois sortes." : windows ? "8 caractères au minimum." : "12 caractères au minimum."} PXE Tools ne vous le remontrera pas.` })} {...montrer(erreurs.motDePasse)} />
            {confirme && <SensitiveInput label="Le même mot de passe" value={r.motDePasse2} onValueChange={(v) => changer({ motDePasse2: v })} autoComplete="new-password" {...montrer(erreurs.motDePasse2)} />}
          </>
        )}
        {serveur && !assistant && (
          <Input label="Clé de produit" required={false} className="font-mono" value={r.cle} onChange={(e) => changer({ cle: e.target.value.trim() })} autoComplete="off" autoCapitalize="characters" spellCheck={false}
            {...(essaye && erreurs.cle ? {} : { description: "Vous pourrez aussi la saisir plus tard dans Windows." })} {...montrer(erreurs.cle)} />
        )}
        {serveur && !assistant && ansible && (
          <Select label="Playbook Ansible après l’installation" className="w-full" value={r.ansible === "choisi" ? r.playbook : ""} onValueChange={(v) => changer(v ? { ansible: "choisi", playbook: String(v) } : { ansible: "modele" })} items={{ "": "Aucun", ...PLAYBOOKS }} />
        )}
        {!debian && !assistant && <p className="m-0 text-sm text-pretty text-kumo-subtle">L’adresse de l’appareil est donnée automatiquement par le réseau (DHCP).</p>}
        {debian && surMesure && modele?.surMesure && (
          <div className="rounded-lg p-3 text-sm ring ring-kumo-hairline">
            <p className="m-0 font-medium text-kumo-default">Réseau prévu par le modèle</p>
            <ul className="mt-1 mb-0 list-none p-0 text-kumo-subtle">{modele.surMesure.reseau.map((l) => <li key={l}>{l}</li>)}</ul>
          </div>
        )}
        {debian && !surMesure && (
          <Collapsible.Root open={avance} onOpenChange={setAvance}>
            <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5 self-start"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Réglages du réseau</Button>} />
            <Collapsible.Panel>
              <div className="flex flex-col gap-4 pt-3 pb-1">
                <Radio.Group legend="Adresse de l’appareil" value={r.reseau} onValueChange={(v) => changer({ reseau: v as Reglages["reseau"] })}>
                  <Radio.Item value="modele" label="Suivre le modèle : automatique" />
                  <Radio.Item value="dhcp" label="Automatique, donnée par votre routeur (DHCP)" />
                  <Radio.Item value="reservation" disabled={!dhcp} label={dhcp ? "Réservée par PXE Tools" : "Réservée par PXE Tools, quand il distribue les adresses"} />
                  <Radio.Item value="fixe" label="Fixe, que vous choisissez" />
                </Radio.Group>
                {a.reservation && (r.reseau === "dhcp" || r.reseau === "fixe") && (
                  <p className="m-0 text-sm text-kumo-subtle">L’adresse réservée actuelle, <span className="donnee">{a.reservation}</span>, sera retirée.</p>
                )}
                {r.reseau === "reservation" && (
                  <Input label="Adresse IPv4 à réserver" className="font-mono" value={r.ip} onChange={(e) => changer({ ip: e.target.value.trim() })} placeholder="192.0.2.50" inputMode="decimal" {...montrer(erreurs.ip)} />
                )}
                {r.reseau === "fixe" && (
                  <div className="grid gap-4 sm:grid-cols-2">
                    <div className="sm:col-span-2"><Input label="Adresse IP" className="font-mono" value={r.ip} onChange={(e) => changer({ ip: e.target.value.trim() })} placeholder="192.0.2.40" inputMode="decimal" {...montrer(erreurs.ip)} /></div>
                    <Input label="Préfixe réseau" className="font-mono" value={r.prefixe} onChange={(e) => changer({ prefixe: e.target.value.trim() })} inputMode="numeric" {...montrer(erreurs.prefixe)} />
                    <Input label="Passerelle" required={false} className="font-mono" value={r.passerelle} onChange={(e) => changer({ passerelle: e.target.value.trim() })} placeholder="192.0.2.1" inputMode="decimal" {...montrer(erreurs.passerelle)} />
                    <div className="sm:col-span-2"><Input label="Serveurs DNS" required={false} className="font-mono" value={r.dns} onChange={(e) => changer({ dns: e.target.value })} {...montrer(erreurs.dns)} /></div>
                  </div>
                )}
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
        )}
        {debian && ansible && (
          <Collapsible.Root open={expert} onOpenChange={setExpert}>
            <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5 self-start"><CaretRightIcon size={12} className={cn("transition-transform duration-200", expert && "rotate-90")} />Avancé : configuration Ansible</Button>} />
            <Collapsible.Panel>
              <div className="flex flex-col gap-4 pt-3 pb-1">
                <Radio.Group legend="Après l’installation" value={r.ansible} onValueChange={(v) => changer({ ansible: v as Reglages["ansible"] })}>
                  <Radio.Item value="modele" label="Suivre le modèle" />
                  <Radio.Item value="sans" label="Installer sans Ansible" />
                  <Radio.Item value="choisi" label="Choisir le playbook et les variables" />
                </Radio.Group>
                {r.ansible === "choisi" && (
                  <>
                    <Select label="Playbook" className="w-full" value={r.playbook} onValueChange={(v) => changer({ playbook: String(v) })} items={PLAYBOOKS} />
                    <InputArea label="Variables supplémentaires (objet JSON)" className="font-mono" rows={3} maxLength={8192} value={r.variables} onChange={(e) => changer({ variables: e.target.value })} spellCheck={false}
                      {...(essaye && erreurs.variables ? {} : { description: "Utilisez Ansible Vault pour les secrets." })} {...montrer(erreurs.variables)} />
                  </>
                )}
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
        )}
        <Retour vers={retour}><Button type="submit" variant="primary">Vérifier avant d’installer</Button></Retour>
      </form>
    </CarteChoix>
  );
}

/* -------------------------------------------------------------------- Vérification */

function EtapeVerification({ a, image, disque, reglages: r, modele, windowsPrevu, test, retour, lancer }: {
  a: Appareil; image: Image; /** Absent quand le modèle décide des disques. */ disque: Disque | null; reglages: Reglages; modele: Modele | undefined;
  windowsPrevu: string | undefined; test: boolean; retour: () => void; lancer: () => void;
}) {
  const [accord, setAccord] = useState(false);
  const [attente, setAttente] = useState(false);
  const [saisie, setSaisie] = useState("");
  const plan = disque ? undefined : modele?.surMesure;
  const effaces = disque ? [disque] : a.disques.slice(0, plan?.disques ?? 1);
  const autres = a.disques.filter((d) => !effaces.includes(d));
  const windows = image.famille === "windows";
  const assistant = windows && r.windows === "assistant";
  const preEffacement = plan?.preEffacement ?? false;
  const lignes: { libelle: string; valeur: ReactNode }[] = [
    { libelle: "Appareil", valeur: !windows && a.nom && a.nom !== r.nom ? `${a.nom}, renommé ${r.nom}` : a.nom ? `${a.nom} (${a.marque} ${a.modele})` : `${a.marque} ${a.modele}` },
    ...(assistant || a.nom === r.nom ? [] : windows ? [{ libelle: "Nom Windows", valeur: r.nom }] : a.nom ? [] : [{ libelle: "Nouveau nom", valeur: r.nom }]),
    { libelle: "Système", valeur: <span className="flex items-center gap-2"><LogoFamille id={image.famille} taille={16} />{nomImage(image)}</span> },
    ...(modele ? [{ libelle: "Modèle", valeur: modele.nom }] : []),
    ...(assistant ? [{ libelle: "Compte", valeur: "À créer sur l’appareil" }] : [{ libelle: "Compte", valeur: compteFinal(image, r, modele) }, { libelle: "Réseau", valeur: plan ? <span className="flex flex-col">{plan.reseau.map((l) => <span key={l}>{l}</span>)}</span> : libelleReseau(r, image) }]),
    ...(plan ? [{ libelle: "Partitions", valeur: plan.resume }] : []),
    ...(r.ansible === "sans" ? [{ libelle: "Ansible", valeur: "Désactivé pour cette installation" }] : r.ansible === "choisi" ? [{ libelle: "Ansible", valeur: r.playbook }, { libelle: "Sources Ansible", valeur: <>Version approuvée, empreinte <span className="donnee">9f2c41ab…</span></> }] : []),
    ...(serieImage(image) && modele && image.famille === "debian" && modele.version !== serieImage(image) ? [{ libelle: "Version", valeur: `${nomImage(image)} à la place de ${modele.version}` }] : []),
  ];
  const pret = accord && (!test || attente) && (!preEffacement || saisie === "EFFACER");
  return (
    <CarteChoix titre={`Installer ${nomImage(image)} ?`} texte={`Relisez, puis confirmez. L’installation commencera ${test ? "après le test des disques, au démarrage suivant de l’appareil par le réseau" : "au prochain démarrage de l’appareil par le réseau"}.${windows ? " Pour Windows, le démarrage et la copie doivent tenir dans l’heure." : ""}`}>
      <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
        {lignes.map((l) => (
          <div key={l.libelle} className="flex gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
            <dt className="w-28 shrink-0 text-kumo-subtle">{l.libelle}</dt>
            <dd className="m-0 min-w-0 flex-1 text-kumo-default">{l.valeur}</dd>
          </div>
        ))}
      </dl>

      <div className="mt-4 overflow-hidden rounded-xl bg-kumo-danger-tint ring ring-kumo-danger/40">
        <div className="flex gap-3 px-4 py-3.5">
          <WarningOctagonIcon size={20} weight="fill" className="mt-0.5 shrink-0 text-kumo-danger" />
          <div className="min-w-0 flex-1 text-base">
            <p className="m-0 font-semibold text-kumo-default">{effaces.length > 1 ? `Ces ${effaces.length} disques seront entièrement effacés` : `Ce disque de ${effaces[0]?.taille} sera entièrement effacé`}</p>
            {preEffacement && <p className="mt-1 mb-0 text-sm text-kumo-default">Le modèle les efface d’abord, puis installe.</p>}
            {effaces.map((d) => (
              <div key={d.id} className="mt-2">
                <p className="m-0 text-sm text-kumo-default">{effaces.length > 1 ? `${d.taille}, ` : ""}{d.modele} · <span className="donnee">{d.chemin}</span></p>
                {d.partitions.length > 0 ? (
                  <>
                    <p className="mt-2 mb-1 text-sm font-medium text-kumo-default">Vous perdrez pour de bon :</p>
                    <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm text-kumo-default">
                      {d.partitions.map((p) => (
                        <li key={p.nom} className="flex justify-between gap-4"><span>{p.contenu}</span><span className="chiffres shrink-0">{p.taille}</span></li>
                      ))}
                    </ul>
                  </>
                ) : (
                  <p className="mt-2 mb-0 text-sm text-kumo-default">Aucun fichier n’y a été détecté lors de l’inventaire.</p>
                )}
              </div>
            ))}
          </div>
        </div>
      </div>
      {windows && windowsPrevu && (
        <Banner className="mt-3" variant="alert" title={`L’installation Windows prévue sur ${windowsPrevu} sera annulée`} description="Le serveur ne prépare qu’un Windows à la fois." />
      )}
      {autres.length > 0 && (
        <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">
          {autres.length > 1 ? "Les autres disques ne sont pas concernés : " : "L’autre disque n’est pas concerné : "}
          {autres.map((d) => `${d.taille}${d.contenu ? ` (${d.contenu})` : ""}`).join(", ")}.
        </p>
      )}

      <div className="mt-5 flex flex-col gap-3">
        {test && <Checkbox checked={attente} onCheckedChange={(v) => setAttente(Boolean(v))} label="Attendre la fin du test avant d’installer. Un disque défectueux annulera l’installation." />}
        <Checkbox checked={accord} onCheckedChange={(v) => setAccord(Boolean(v))} label={effaces.length > 1 ? "J’ai compris que le contenu de ces disques sera perdu" : disque && disque.partitions.length > 0 ? `J’ai compris que ${disque.contenu === "Windows 11" || disque.contenu?.startsWith("Debian") ? `${disque.contenu} et ses fichiers seront perdus` : "le contenu de ce disque sera perdu"}` : "J’ai compris que ce disque sera effacé"} />
        {preEffacement && <Input label="Saisissez EFFACER pour confirmer l’effacement préalable" value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />}
      </div>
      <Retour vers={retour}>
        <Button variant="destructive" disabled={!pret} onClick={lancer}>{effaces.length > 1 ? "Effacer les disques et installer" : "Effacer le disque et installer"}</Button>
      </Retour>
    </CarteChoix>
  );
}
