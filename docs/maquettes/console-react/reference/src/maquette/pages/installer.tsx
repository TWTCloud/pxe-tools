import { Button, Checkbox, Collapsible, Input, LinkButton, Radio, Select, SensitiveInput, cn } from "@cloudflare/kumo";
import { ArrowLeftIcon, CaretRightIcon, CheckIcon, HardDriveIcon, ProhibitIcon, WarningIcon, WarningOctagonIcon, XIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import marque from "../assets/marque.svg";
import { Cadre, LogoFamille, iconeAppareil } from "../composants.tsx";
import { famille, type Appareil, type Disque, type Image } from "../donnees.ts";
import { annoncer, nomAppareil, nomImage, programmer, refaireInventaire, useMaquette } from "../magasin.ts";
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
  reseau: "modele" | "dhcp" | "fixe";
  ip: string;
  masque: string;
  passerelle: string;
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
  switch (a.etat) {
    case "echec":
      return { titre: "Refaites d’abord l’inventaire", texte: "La dernière opération a échoué. PXE Tools doit relire l’appareil avant de l’installer : cela prend deux minutes et n’efface rien.", action: { libelle: "Refaire l’inventaire", faire: () => { refaireInventaire(a.id); annoncer("Inventaire demandé", nomAppareil(a), "info"); } } };
    case "inventaire":
      return { titre: "PXE Tools lit encore le matériel", texte: "Laissez l’appareil allumé. L’installation sera possible ici dans une à deux minutes, sans rien recharger." };
    case "inconnu":
      return { titre: "Indiquez d’abord comment la dernière installation s’est terminée", texte: "Son suivi a été clôturé avant la fin. Sa fiche permet de dire s’il est installé ou s’il faut recommencer.", action: { libelle: "Ouvrir la fiche", faire: () => aller(`/appareils/${a.id}`) } };
    case "attendu":
      return { titre: "Cet appareil n’a pas encore démarré par le réseau", texte: "PXE Tools ne connaît pas encore ses disques. Démarrez-le par le réseau, puis revenez ici." };
    case "programmee":
    case "installation":
      return { titre: "Une installation est déjà prévue", texte: "Ouvrez son suivi pour savoir où elle en est, ou pour l’annuler si elle n’a pas commencé.", action: { libelle: "Ouvrir le suivi", faire: () => aller(`/appareils/${a.id}/suivi`) } };
    case "diagnostic":
      return { titre: "Un test de disque est en cours", texte: "L’installation sera possible quand il sera terminé." };
    default:
      return null;
  }
}

const refusImage = (a: Appareil, i: Image): string | undefined => {
  if (i.etat === "telechargement") return `Téléchargement en cours : ${i.progres} %`;
  if (i.etat !== "prete") return "Cette image n’est pas utilisable.";
  if (famille(i.famille).uefi && a.micrologiciel !== "UEFI") return "Demande un démarrage UEFI, que cet appareil n’a pas.";
  return undefined;
};

export function Installer({ appareil: a }: { appareil: Appareil }) {
  const { images, modeles } = useMaquette();
  const { parametres } = useRoute();
  const voulu = images.find((i) => i.id === parametres.get("systeme"));
  const depart = voulu && !refusImage(a, voulu) ? voulu : null;
  const [etape, setEtape] = useState<EtapeId>(depart ? "disque" : "systeme");
  const [image, setImage] = useState<Image | null>(depart);
  const [disque, setDisque] = useState<Disque | null>(null);
  const [reglages, setReglages] = useState<Reglages>({
    nom: a.nom ?? "", modeleId: "standard", compte: "admin", motDePasse: "", courriel: "", windows: "auto", reseau: "modele", ip: "", masque: "255.255.255.0", passerelle: "",
  });
  const index = ETAPES_INSTALLATION.findIndex((e) => e.id === etape);
  const obstacle = blocage(a);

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

  const valeurs = [image ? nomImage(image) : undefined, disque ? `${disque.taille}, ${disque.type}` : undefined, reglages.nom || undefined];

  return (
    <Cadrage
      titre="Installer un système"
      sousTitre={sujet}
      fermer={`/appareils/${a.id}`}
      etapes={<Repere etape={index} valeurs={valeurs} revenir={setEtape} />}
      pied={
        etape === "systeme" ? <>Le système voulu n’est pas dans la liste ? <a href={lien("/systemes/catalogue")} className="font-medium text-kumo-default underline">Ouvrir le catalogue</a></>
          : etape === "verification" ? "Vous pourrez encore annuler tant que l’appareil n’a pas redémarré."
          : etape === "disque" ? "Rien n’est effacé avant la dernière étape." : undefined
      }
    >
      {etape === "systeme" && (
        <CarteChoix titre="Quel système installer ?" texte="Dans le doute, prenez Debian : il fonctionne sur tous les appareils.">
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {images.map((i) => {
              const refus = refusImage(a, i);
              return (
                <Choix
                  key={i.id} refuse={Boolean(refus)} choisi={image?.id === i.id}
                  icone={<Cadre><LogoFamille id={i.famille} taille={20} /></Cadre>} titre={nomImage(i)} texte={refus ?? famille(i.famille).usage}
                  surClic={() => { setImage(i); setEtape("disque"); }}
                />
              );
            })}
          </ul>
        </CarteChoix>
      )}

      {etape === "disque" && (
        <CarteChoix titre="Sur quel disque ?" texte={a.disques.length > 1 ? "Le disque choisi sera entièrement effacé. Les autres ne sont pas concernés." : "C’est le seul disque de l’appareil. Il sera entièrement effacé."}>
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {a.disques.map((d) => (
              <Choix
                key={d.id} choisi={disque?.id === d.id}
                icone={<Cadre><HardDriveIcon size={18} /></Cadre>}
                titre={<>{d.taille} <span className="font-normal text-kumo-subtle">{d.type}</span></>}
                texte={<>
                  <span className="block">{d.modele} · <span className="donnee">{d.chemin}</span></span>
                  <span className={cn("mt-1 block", d.contenu ? "font-medium text-kumo-default" : "text-kumo-subtle")}>{d.contenu ? `Contient : ${d.contenu}` : "Vide : aucun fichier détecté"}</span>
                  {d.sante === "a-surveiller" && <span className="mt-1 flex items-center gap-1.5 text-kumo-warning"><WarningIcon size={14} weight="fill" />Disque fatigué : choisissez-en un autre si possible</span>}
                </>}
                surClic={() => { setDisque(d); setEtape("reglages"); }}
              />
            ))}
          </ul>
          <Retour vers={() => setEtape("systeme")} />
        </CarteChoix>
      )}

      {etape === "reglages" && image && (
        <EtapeReglages image={image} modeles={modeles} reglages={reglages} changer={(c) => setReglages((r) => ({ ...r, ...c }))} suite={() => setEtape("verification")} retour={() => setEtape("disque")} />
      )}

      {etape === "verification" && image && disque && (
        <EtapeVerification
          a={a} image={image} disque={disque} reglages={reglages} modele={modeles.find((m) => m.id === reglages.modeleId)?.nom} retour={() => setEtape("reglages")}
          lancer={() => {
            programmer(a.id, {
              imageId: image.id, modeleId: image.famille === "debian" ? reglages.modeleId : image.famille === "windows" && reglages.windows === "auto" ? "poste" : null, disqueId: disque.id, nom: reglages.nom,
              reseau: libelleReseau(reglages, image), compte: compteFinal(image, reglages),
            });
            aller(`/appareils/${a.id}/suivi`);
            annoncer("Installation programmée", "Il ne reste qu’à démarrer l’appareil.");
          }}
        />
      )}
    </Cadrage>
  );
}

const compteFinal = (image: Image, r: Reglages) => (image.famille === "debian" ? "atelier" : image.famille === "proxmox" ? "root" : r.compte);
const libelleReseau = (r: Reglages, image: Image) =>
  r.reseau === "fixe" ? `Adresse fixe ${r.ip}` : r.reseau === "modele" && image.famille === "debian" ? "Selon le modèle : automatique (DHCP)" : "Automatique (DHCP)";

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

function EtapeReglages({ image, modeles, reglages: r, changer, suite, retour }: {
  image: Image; modeles: { id: string; nom: string; famille: string; resume: string; compte: string }[]; reglages: Reglages; changer: (c: Partial<Reglages>) => void; suite: () => void; retour: () => void;
}) {
  const [essaye, setEssaye] = useState(false);
  const [avance, setAvance] = useState(r.reseau === "fixe");
  const debian = image.famille === "debian";
  const windows = image.famille === "windows";
  const proxmox = image.famille === "proxmox";
  const assistant = windows && r.windows === "assistant";
  const demandeCompte = !debian && !assistant;
  const modele = modeles.find((m) => m.id === r.modeleId);

  const erreurs = {
    nom: assistant ? undefined
      : proxmox ? (DOMAINE.test(r.nom) ? undefined : "Proxmox demande un nom complet, avec un point. Exemple : serveur-01.exemple.test")
      : !r.nom ? "Donnez un nom à l’appareil. Exemple : atelier-10"
      : !NOM_VALIDE.test(r.nom) ? "Lettres sans accent, chiffres et tirets seulement. Exemple : atelier-10"
      : windows && r.nom.length > 15 ? "15 caractères au plus pour Windows." : undefined,
    compte: demandeCompte && !proxmox && !/^[a-z_][a-z0-9_-]{0,31}$/.test(r.compte) ? "Minuscules sans accent et chiffres. Exemple : admin" : undefined,
    motDePasse: demandeCompte && r.motDePasse.length < 12 ? "12 caractères au minimum." : undefined,
    courriel: proxmox && !/^\S+@\S+\.\S+$/.test(r.courriel) ? "Proxmox y envoie ses alertes. Exemple : admin@exemple.test" : undefined,
    ip: r.reseau === "fixe" && !IPV4.test(r.ip) ? "Exemple : 192.0.2.40" : undefined,
    masque: r.reseau === "fixe" && !IPV4.test(r.masque) ? "Exemple : 255.255.255.0" : undefined,
    passerelle: r.reseau === "fixe" && !IPV4.test(r.passerelle) ? "L’adresse de votre routeur. Exemple : 192.0.2.1" : undefined,
  };
  const montrer = (e: string | undefined) => (essaye && e ? { error: e, "aria-invalid": true } : {});

  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    setEssaye(true);
    if (erreurs.ip || erreurs.masque || erreurs.passerelle) setAvance(true);
    if (Object.values(erreurs).some(Boolean)) {
      window.setTimeout(() => document.querySelector<HTMLElement>("form [aria-invalid=true]")?.focus(), 50);
      return;
    }
    suite();
  };

  return (
    <CarteChoix titre="Comment s’appellera-t-il ?" texte={debian ? "Le modèle s’occupe du compte et des logiciels de base." : assistant ? undefined : "Ces informations serviront à vous connecter une fois le système installé."}>
      <form noValidate onSubmit={envoyer} className="flex flex-col gap-5">
        {windows && (
          <Radio.Group legend="Premier démarrage de Windows" value={r.windows} onValueChange={(v) => changer({ windows: v as Reglages["windows"] })}>
            <Radio.Item value="auto" label="Tout préparer : Windows sera prêt à utiliser" />
            <Radio.Item value="assistant" label="Répondre aux questions de Windows sur l’appareil" />
          </Radio.Group>
        )}
        {!assistant && (
          <Input label="Nom de l’appareil" value={r.nom} onChange={(e) => changer({ nom: e.target.value.trim() })} placeholder={proxmox ? "serveur-01.exemple.test" : "atelier-10"} autoComplete="off" autoCapitalize="none" spellCheck={false}
            {...(essaye && erreurs.nom ? {} : { description: "Il servira à le reconnaître sur le réseau." })} {...montrer(erreurs.nom)} />
        )}
        {debian && (
          <Select label="Modèle d’installation" className="w-full" value={r.modeleId} onValueChange={(v) => changer({ modeleId: String(v) })}
            items={Object.fromEntries(modeles.filter((m) => m.famille === "debian").map((m) => [m.id, m.nom]))}
            description={modele && `${modele.resume} Compte : ${modele.compte}.`} />
        )}
        {demandeCompte && (
          <>
            {proxmox ? (
              <Input label="Adresse e-mail" type="email" value={r.courriel} onChange={(e) => changer({ courriel: e.target.value })} placeholder="admin@exemple.test" autoComplete="off" {...montrer(erreurs.courriel)} />
            ) : (
              <Input label="Compte à créer" value={r.compte} onChange={(e) => changer({ compte: e.target.value.trim() })} autoComplete="off" autoCapitalize="none" spellCheck={false} {...montrer(erreurs.compte)} />
            )}
            <SensitiveInput label={proxmox ? "Mot de passe du compte root" : "Mot de passe"} value={r.motDePasse} onValueChange={(v) => changer({ motDePasse: v })} autoComplete="new-password"
              {...(essaye && erreurs.motDePasse ? {} : { description: "12 caractères au minimum. PXE Tools ne vous le remontrera pas." })} {...montrer(erreurs.motDePasse)} />
          </>
        )}
        {!assistant && (
          <Collapsible.Root open={avance} onOpenChange={setAvance}>
            <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5 self-start"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Réglages du réseau</Button>} />
            <Collapsible.Panel>
              <div className="flex flex-col gap-4 pt-3 pb-1">
                <Radio.Group legend="Adresse de l’appareil" value={r.reseau} onValueChange={(v) => changer({ reseau: v as Reglages["reseau"] })}>
                  {debian && <Radio.Item value="modele" label="Suivre le modèle : automatique" />}
                  {!debian && <Radio.Item value="modele" label="Automatique, donnée par votre routeur (conseillé)" />}
                  {debian && <Radio.Item value="dhcp" label="Automatique, donnée par votre routeur (DHCP)" />}
                  <Radio.Item value="fixe" label="Fixe, que vous choisissez" />
                </Radio.Group>
                {r.reseau === "fixe" && (
                  <div className="grid gap-4 sm:grid-cols-2">
                    <div className="sm:col-span-2"><Input label="Adresse IP" className="font-mono" value={r.ip} onChange={(e) => changer({ ip: e.target.value.trim() })} placeholder="192.0.2.40" inputMode="decimal" {...montrer(erreurs.ip)} /></div>
                    <Input label="Masque" className="font-mono" value={r.masque} onChange={(e) => changer({ masque: e.target.value.trim() })} inputMode="decimal" {...montrer(erreurs.masque)} />
                    <Input label="Passerelle" className="font-mono" value={r.passerelle} onChange={(e) => changer({ passerelle: e.target.value.trim() })} placeholder="192.0.2.1" inputMode="decimal" {...montrer(erreurs.passerelle)} />
                  </div>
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

function EtapeVerification({ a, image, disque, reglages: r, modele, retour, lancer }: { a: Appareil; image: Image; disque: Disque; reglages: Reglages; modele: string | undefined; retour: () => void; lancer: () => void }) {
  const [accord, setAccord] = useState(false);
  const autres = a.disques.filter((d) => d.id !== disque.id);
  const assistant = image.famille === "windows" && r.windows === "assistant";
  const lignes: { libelle: string; valeur: ReactNode }[] = [
    { libelle: "Appareil", valeur: a.nom && a.nom !== r.nom ? `${a.nom}, renommé ${r.nom}` : a.nom ? `${a.nom} (${a.marque} ${a.modele})` : `${a.marque} ${a.modele}` },
    ...(assistant || a.nom === r.nom ? [] : a.nom ? [] : [{ libelle: "Nouveau nom", valeur: r.nom }]),
    { libelle: "Système", valeur: <span className="flex items-center gap-2"><LogoFamille id={image.famille} taille={16} />{nomImage(image)}</span> },
    ...(image.famille === "debian" && modele ? [{ libelle: "Modèle", valeur: modele }] : []),
    ...(assistant ? [{ libelle: "Compte", valeur: "À créer sur l’appareil" }] : [{ libelle: "Compte", valeur: compteFinal(image, r) }, { libelle: "Réseau", valeur: libelleReseau(r, image) }]),
  ];
  return (
    <CarteChoix titre={`Installer ${nomImage(image)} ?`} texte="Relisez, puis confirmez. L’installation commencera au prochain démarrage de l’appareil par le réseau.">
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
            <p className="m-0 font-semibold text-kumo-default">Ce disque de {disque.taille} sera entièrement effacé</p>
            <p className="mt-0.5 mb-0 text-sm text-kumo-default">{disque.modele} · <span className="donnee">{disque.chemin}</span></p>
            {disque.partitions.length > 0 ? (
              <>
                <p className="mt-3 mb-1 text-sm font-medium text-kumo-default">Vous perdrez pour de bon :</p>
                <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm text-kumo-default">
                  {disque.partitions.map((p) => (
                    <li key={p.nom} className="flex justify-between gap-4"><span>{p.contenu}</span><span className="chiffres shrink-0">{p.taille}</span></li>
                  ))}
                </ul>
              </>
            ) : (
              <p className="mt-2 mb-0 text-sm text-kumo-default">Aucun fichier n’y a été détecté lors de l’inventaire.</p>
            )}
          </div>
        </div>
      </div>
      {autres.length > 0 && (
        <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">
          {autres.length > 1 ? "Les autres disques ne sont pas concernés : " : "L’autre disque n’est pas concerné : "}
          {autres.map((d) => `${d.taille}${d.contenu ? ` (${d.contenu})` : ""}`).join(", ")}.
        </p>
      )}

      <div className="mt-5">
        <Checkbox checked={accord} onCheckedChange={(v) => setAccord(Boolean(v))} label={disque.partitions.length > 0 ? `J’ai compris que ${disque.contenu === "Windows 11" || disque.contenu?.startsWith("Debian") ? `${disque.contenu} et ses fichiers seront perdus` : "le contenu de ce disque sera perdu"}` : "J’ai compris que ce disque sera effacé"} />
      </div>
      <Retour vers={retour}>
        <Button variant="destructive" disabled={!accord} onClick={lancer}>Effacer le disque et installer</Button>
      </Retour>
    </CarteChoix>
  );
}
