/** Le premier démarrage, du code affiché par le serveur jusqu’à l’ouverture de la console. */
import { Banner, Button, Checkbox, ClipboardText, Collapsible, InlineCopyText, Input, Loader, Meter, Radio, SensitiveInput, Switch, cn } from "@cloudflare/kumo";
import { CaretRightIcon, CheckCircleIcon, EyeIcon, NetworkIcon, TerminalWindowIcon, WarningIcon } from "@phosphor-icons/react";
import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Actions, Cadrage, CarteChoix, Choix, Repere, Retour } from "../cadrage.tsx";
import { Cadre, Copiable, Depliable, Details } from "../composants.tsx";
import { Phases, SansReponse, SelecteurEtat, type Phase } from "../etats.tsx";
import { annoncer, changerParc, montrerSituations } from "../magasin.ts";
import { aller, lien, remplacer, useRoute } from "../route.ts";
import { DOSSIER_IMPORT, FenetreStockage } from "./stockage.tsx";

type EtapeId = "code" | "compte" | "usage" | "reseau" | "verification";
const ETAPES: { id: EtapeId; titre: string }[] = [
  { id: "code", titre: "Accès au serveur" },
  { id: "compte", titre: "Votre compte" },
  { id: "usage", titre: "Usage" },
  { id: "reseau", titre: "Réseau" },
  { id: "verification", titre: "Vérification" },
];

const INSTALLEE = "0.1.0 bêta 49";
const NOUVELLE = "0.1.0 bêta 50";

type RoleReseau = "proxy" | "externe" | "serveur";
interface Reponses {
  identifiant: string;
  usage: "reseau" | "decouvrir" | "distance";
  role: RoleReseau;
  prises: string[];
  debut: string;
  fin: string;
  passerelle: string;
  dns: string;
  acceptes: string;
  annonces: string;
  dossier: string;
  ansible: boolean;
  depot: string;
}

const DEPART: Reponses = {
  identifiant: "admin", usage: "reseau", role: "proxy", prises: ["eth0"], debut: "192.0.2.100", fin: "192.0.2.200", passerelle: "192.0.2.1", dns: "192.0.2.1",
  acceptes: "", annonces: "", dossier: DOSSIER_IMPORT, ansible: false, depot: "",
};

const ADRESSES: Record<RoleReseau, string> = { proxy: "Box ou routeur", externe: "DHCP déjà réglé", serveur: "TWT Deploy" };
const USAGES: Record<Reponses["usage"], string> = { reseau: "Installer par le réseau", decouvrir: "Découvrir la console", distance: "Serveurs déjà installés" };

const ETATS = [
  { titre: "Serveur", etats: [
    { chemin: "/init/code", libelle: "Code à saisir" },
    { chemin: "/init/code?etat=lien", libelle: "Code repris du lien" },
    { chemin: "/init/code?etat=conteneur", libelle: "Code, avec Docker" },
    { chemin: "/init/code?etat=refuse", libelle: "Code refusé" },
    { chemin: "/init/code?etat=attente", libelle: "Trop d’essais" },
    { chemin: "/init/code?etat=expire", libelle: "Code à redonner" },
    { chemin: "/init/code?etat=occupe", libelle: "Serveur occupé" },
    { chemin: "/init/code?etat=mis-a-jour", libelle: "Nouveau code après mise à jour" },
  ] },
  { titre: "Mise à jour", etats: [
    { chemin: "/init/mise-a-jour?etat=recherche", libelle: "Recherche" },
    { chemin: "/init/mise-a-jour", libelle: "Mise à jour proposée" },
    { chemin: "/init/mise-a-jour?etat=docker", libelle: "Proposée, avec Docker" },
    { chemin: "/init/mise-a-jour?etat=indisponible", libelle: "Recherche impossible" },
    { chemin: "/init/mise-a-jour?etat=telechargement", libelle: "Téléchargement" },
    { chemin: "/init/mise-a-jour?etat=reconnexion", libelle: "Reconnexion" },
    { chemin: "/init/mise-a-jour?etat=muette", libelle: "Console toujours muette" },
    { chemin: "/init/mise-a-jour?etat=echec", libelle: "Échec" },
    { chemin: "/init/mise-a-jour?etat=occupe", libelle: "Mise à jour, serveur occupé" },
    { chemin: "/init/mise-a-jour?etat=changee", libelle: "Version changée entre-temps" },
  ] },
  { titre: "Compte et usage", etats: [
    { chemin: "/init/compte", libelle: "Compte" },
    { chemin: "/init/usage", libelle: "Usage" },
    { chemin: "/init/usage?etat=reprise", libelle: "Reprise après connexion" },
    { chemin: "/init/usage?etat=distance", libelle: "Usage sans PXE (à venir)" },
  ] },
  { titre: "Réseau", etats: [
    { chemin: "/init/reseau", libelle: "Réseau" },
    { chemin: "/init/reseau?etat=prises", libelle: "Plusieurs prises" },
    { chemin: "/init/reseau?etat=sans-prise", libelle: "Aucune prise" },
    { chemin: "/init/reseau?etat=adresse-variable", libelle: "Adresse du serveur variable" },
    { chemin: "/init/reseau?etat=muet", libelle: "Réseau, serveur muet" },
    { chemin: "/init/reseau?etat=change", libelle: "Adresse changée" },
  ] },
  { titre: "Vérification", etats: [
    { chemin: "/init/verification", libelle: "Vérification" },
    { chemin: "/init/verification?etat=change", libelle: "Réglages changés ailleurs" },
    { chemin: "/init/verification?etat=muet", libelle: "Vérification, serveur muet" },
    { chemin: "/init/modeles", libelle: "Modèles depuis Git" },
    { chemin: "/init/modeles?etat=prive", libelle: "Dépôt inaccessible" },
    { chemin: "/init/modeles?etat=plusieurs", libelle: "Plusieurs profils" },
    { chemin: "/init/modeles?etat=aucun", libelle: "Aucun profil" },
  ] },
  { titre: "Réinitialisation", etats: [
    { chemin: "/init/reinitialisation", libelle: "Réinitialisation" },
    { chemin: "/init/reinitialisation?etat=reconnexion", libelle: "Réinitialisation, reconnexion" },
    { chemin: "/init/reinitialisation?etat=interrompue", libelle: "Interrompue" },
    { chemin: "/init/reinitialisation?etat=reseau-actif", libelle: "Interrompue, réseau encore actif" },
  ] },
];

export function PremierDemarrage() {
  const { segments, parametres } = useRoute();
  const page = segments[1] ?? "code";
  const etat = parametres.get("etat");
  const [r, setR] = useState(DEPART);
  const changer = (c: Partial<Reponses>) => setR((x) => ({ ...x, ...c }));

  // La zone qui défile est hors de React : sans cela, une étape s’ouvrirait au milieu.
  useEffect(() => { document.getElementById("contenu")?.scrollTo({ top: 0 }); }, [page, etat]);

  const outils = <SelecteurEtat groupes={ETATS} />;
  const cle = `${page}-${etat}`;
  if (page === "reinitialisation") return <Cadrage titre="Réinitialisation" sousTitre={<Serveur />} outils={outils}><Reinitialisation key={cle} etat={etat} /></Cadrage>;

  const etape: EtapeId = page === "mise-a-jour" ? "code" : page === "modeles" ? "verification" : ETAPES.some((e) => e.id === page) ? (page as EtapeId) : "code";
  const sansReseau = r.usage !== "reseau";
  const etapes = ETAPES.filter((e) => e.id !== "reseau" || !sansReseau);
  const valeurs: Record<EtapeId, string | undefined> = { code: "Code accepté", compte: r.identifiant, usage: USAGES[r.usage], reseau: ADRESSES[r.role], verification: undefined };

  return (
    <Cadrage
      titre="Premier démarrage"
      sousTitre={<Serveur />}
      outils={outils}
      etapes={<Repere marque closes={2} etapes={etapes} etape={etapes.findIndex((e) => e.id === etape)} valeurs={etapes.map((e) => valeurs[e.id])} revenir={(id) => aller(`/init/${id}`)} />}
      pied={page === "code" && (!etat || etat === "lien" || etat === "conteneur") ? "TWT Deploy installe des systèmes sur vos appareils par le réseau, sans clé USB. Quelques questions, puis la console s’ouvre."
        : page === "usage" ? "Vous pourrez changer d’avis dans les réglages."
        : page === "reseau" ? "Rien ne change sur votre réseau avant la dernière étape."
        : undefined}
    >
      {page === "mise-a-jour" ? <MiseAJour key={cle} etat={etat} />
        : page === "compte" ? <CompteAdmin key={cle} r={r} changer={changer} />
        : page === "usage" ? <Usage key={cle} etat={etat} r={r} changer={changer} />
        : page === "reseau" ? <Reseau key={cle} etat={etat} r={r} changer={changer} />
        : page === "verification" ? <Verification key={cle} etat={etat} r={r} changer={changer} />
        : page === "modeles" ? <ModelesGit key={cle} etat={etat} r={r} changer={changer} />
        : <Code key={cle} etat={etat} />}
    </Cadrage>
  );
}

const Serveur = () => <>Serveur <span className="donnee">192.0.2.10</span></>;

/* ------------------------------------------------------------------------ Serveur */

/** Une commande longue se lit en entier : un champ d’une ligne en cacherait la fin. */
const CommandeLongue = ({ texte }: { texte: string }) => (
  <div className="rounded-lg px-3 py-2.5 text-sm leading-6 ring ring-kumo-line">
    <InlineCopyText variant="mono" truncate={false} className="w-full items-start text-left [&>span:first-child]:flex-1 [&>span:first-child]:[overflow-wrap:anywhere] [&_svg]:mt-1 [&_svg]:opacity-100" labels={{ copyAction: "Copier la commande", copied: "Copié" }}>{texte}</InlineCopyText>
  </div>
);

const Commande = ({ texte }: { texte: string }) => <ClipboardText text={texte} labels={{ copyAction: "Copier la commande" }} tooltip={{ text: "Copier", copiedText: "Copié" }} className="w-full" />;

function Code({ etat }: { etat: string | null }) {
  const lienOuvert = etat === "lien";
  const [code, setCode] = useState(lienOuvert ? "4821-0673" : etat === "refuse" || etat === "attente" ? "4821-0637" : "");
  const [refuse, setRefuse] = useState(etat === "refuse");
  const [vide, setVide] = useState(false);
  const [reste, setReste] = useState(etat === "attente" ? 24 : 0);
  const [envoi, setEnvoi] = useState(false);

  // Le décompte suit l’horloge, pas une action : il lui faut une minuterie.
  useEffect(() => {
    if (reste === 0) return;
    const m = window.setTimeout(() => setReste(reste - 1), 1000);
    return () => window.clearTimeout(m);
  }, [reste]);

  if (etat === "occupe")
    return (
      <CarteChoix titre="Le serveur est occupé" texte="Une configuration ou une mise à jour est déjà en cours, peut-être dans un autre onglet. Attendez qu’elle se termine.">
        <Actions><Button variant="primary" onClick={() => remplacer("/init/code")}>Réessayer</Button></Actions>
      </CarteChoix>
    );

  const saisir = (brut: string) => {
    setRefuse(false);
    setVide(false);
    // Le tiret se pose seul ; les codes plus longs des anciennes versions passent tels quels.
    setCode(/^\d{5,8}$/.test(brut) ? `${brut.slice(0, 4)}-${brut.slice(4)}` : brut);
  };
  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    if (reste > 0) return;
    if (!code.trim()) { setVide(true); return; }
    setEnvoi(true);
    window.setTimeout(() => aller(etat === "mis-a-jour" ? "/init/compte" : "/init/mise-a-jour?etat=recherche"), 700);
  };
  const erreur = reste > 0 ? "Cinq codes refusés de suite. Profitez de la pause pour relire le code sur le serveur."
    : refuse ? "Ce n’est pas le code actuel. Il change à chaque redémarrage de TWT Deploy : relisez-le sur le serveur." : vide ? "Saisissez le code affiché par le serveur." : undefined;

  return (
    <CarteChoix titre={lienOuvert ? "Votre code est déjà rempli" : "Entrez le code de configuration"} texte={lienOuvert ? "Il vient du lien d’installation. Il prouve que ce serveur est bien le vôtre." : "Il prouve que ce serveur est bien le vôtre. Vous le trouvez à la fin de l’installation, dans le terminal."}>
      {etat === "expire" && <Banner className="mb-5" title="Redonnez le code pour continuer" description="Par sécurité, il est redemandé au bout de 15 minutes." />}
      {etat === "mis-a-jour" && <Banner className="mb-5" variant="secondary" icon={<CheckCircleIcon size={18} weight="fill" className="text-kumo-success" />} title={`TWT Deploy ${NOUVELLE} est installé`} description="Le redémarrage a changé le code. Affichez le nouveau avec la commande ci-dessous." />}
      <form noValidate onSubmit={envoyer}>
        <Input
          label="Code de configuration" size="lg" className="w-full font-mono text-lg tracking-[0.08em]" placeholder="0123-4567" value={code} onChange={(e) => saisir(e.target.value)}
          autoComplete="off" autoCapitalize="off" spellCheck={false} inputMode="numeric" autoFocus disabled={reste > 0}
          {...(erreur ? { error: erreur, "aria-invalid": true } : lienOuvert ? {} : { description: "Le tiret est facultatif." })}
        />
        {!lienOuvert && (
          <div className="mt-6 border-t border-kumo-hairline pt-5">
            <p className="mt-0 mb-2.5 text-base text-kumo-default">{etat === "conteneur" ? "Pour l’afficher de nouveau, lancez dans le conteneur :" : "Pour l’afficher de nouveau, lancez sur le serveur :"}</p>
            <Commande texte={etat === "conteneur" ? "cat /run/pxe-tools-guided/setup-code" : "sudo pxe-tools setup"} />
          </div>
        )}
        <Actions><Button type="submit" variant="primary" loading={envoi} disabled={reste > 0}>{reste > 0 ? <span className="chiffres">Réessayer dans {reste} s</span> : "Continuer"}</Button></Actions>
      </form>
    </CarteChoix>
  );
}

/* -------------------------------------------------------------------- Mise à jour */

const barre = (valeur: number) => <Meter label="Paquet signé de TWT Deploy" value={valeur} customValue={`${valeur} %`} className="mt-2 w-full" indicatorClassName="bg-kumo-contrast bg-none" />;

function MiseAJour({ etat }: { etat: string | null }) {
  const [progres, setProgres] = useState(38);
  const passer = () => aller("/init/compte");

  // L’avancement vient du serveur : la maquette le remplace par des minuteries.
  useEffect(() => {
    const etapes: Record<string, [string, number]> = { recherche: ["/init/mise-a-jour", 2600], reconnexion: ["/init/code?etat=mis-a-jour", 5000] };
    const suite = etat ? etapes[etat] : undefined;
    if (suite) {
      const m = window.setTimeout(() => remplacer(suite[0]), suite[1]);
      return () => window.clearTimeout(m);
    }
    if (etat !== "telechargement") return;
    const m = window.setTimeout(() => (progres >= 100 ? remplacer("/init/mise-a-jour?etat=reconnexion") : setProgres(Math.min(100, progres + 7))), 700);
    return () => window.clearTimeout(m);
  }, [etat, progres]);

  if (etat === "recherche")
    return (
      <CarteChoix titre="Recherche d’une version plus récente" texte="Une demi-minute au plus.">
        <div className="flex items-center gap-3 text-base text-kumo-default" role="status"><Loader size={16} aria-hidden="true" />Le serveur interroge le dépôt de TWT Deploy.</div>
        <Actions><Button variant="ghost" onClick={passer}>Continuer sans attendre</Button></Actions>
      </CarteChoix>
    );

  if (etat === "indisponible")
    return (
      <CarteChoix titre="Impossible de chercher une mise à jour" texte="Le serveur n’a pas pu joindre le dépôt de TWT Deploy. Vérifiez son accès à Internet : il en aura besoin pour télécharger les systèmes.">
        <Actions>
          <Button variant="ghost" className="sm:mr-auto sm:-ml-3" onClick={passer}>Continuer quand même</Button>
          <Button variant="primary" onClick={() => remplacer("/init/mise-a-jour?etat=recherche")}>Réessayer</Button>
        </Actions>
      </CarteChoix>
    );

  if (etat === "telechargement" || etat === "reconnexion") {
    const coupe = etat === "reconnexion";
    const phases: Phase[] = [
      { titre: "Téléchargement", etat: coupe || progres >= 100 ? "faite" : "encours", ...(coupe || progres >= 100 ? {} : { detail: barre(progres) }) },
      { titre: "Vérification et installation", etat: coupe ? "faite" : progres >= 100 ? "encours" : "attente" },
      { titre: "Redémarrage de la console", etat: coupe ? "encours" : "attente", ...(coupe ? { detail: "La console est coupée un instant. Cette page se reconnecte seule." } : {}) },
    ];
    return (
      <CarteChoix titre={`Installation de TWT Deploy ${NOUVELLE}`} texte="Gardez cette page ouverte. Un nouveau code vous sera demandé à la fin.">
        <Phases phases={phases} />
      </CarteChoix>
    );
  }

  if (etat === "muette")
    return (
      <CarteChoix titre="La console ne répond toujours pas" texte="La mise à jour est peut-être terminée. Si la page reste muette, vérifiez sur le serveur que TWT Deploy a bien redémarré.">
        <Actions><Button variant="primary" onClick={() => remplacer("/init/code?etat=mis-a-jour")}>Vérifier de nouveau</Button></Actions>
      </CarteChoix>
    );

  if (etat === "docker")
    return (
      <CarteChoix titre={`TWT Deploy ${NOUVELLE} est disponible`} texte="Rien n’est encore configuré : c’est le bon moment. Avec Docker, la mise à jour se fait sur le serveur.">
        <ol className="m-0 flex list-none flex-col gap-5 p-0">
          <li>
            <p className="mt-0 mb-2 text-base text-kumo-default">1. Dans la configuration de Docker Compose, remplacez cette ligne :</p>
            <CommandeLongue texte="PXE_TOOLS_IMAGE=ghcr.io/twtcloud/pxe-tools:0.1.0-beta.50" />
          </li>
          <li>
            <p className="mt-0 mb-2 text-base text-kumo-default">2. Relancez TWT Deploy :</p>
            <CommandeLongue texte="docker compose -f compose/docker-compose.yml up -d --pull always pxe-tools" />
          </li>
        </ol>
        <p className="mt-5 mb-0 text-sm text-pretty text-kumo-subtle">Rouvrez ensuite cette page : un nouveau code vous sera demandé.</p>
        <Actions><Button variant="secondary" onClick={passer}>Garder la version {INSTALLEE}</Button></Actions>
      </CarteChoix>
    );

  const arret = {
    echec: { titre: "La mise à jour n’a pas abouti", texte: "Vous pouvez recommencer, ou poursuivre avec la version installée." },
    occupe: { titre: "Le serveur est occupé", texte: "Une autre opération doit se terminer avant la mise à jour." },
    changee: { titre: "La version proposée a changé", texte: "Une version plus récente vient de paraître. Rien n’a été installé." },
  }[etat ?? ""];
  if (arret)
    return (
      <CarteChoix titre={arret.titre} texte={arret.texte}>
        <Actions>
          <Button variant="ghost" className="sm:mr-auto sm:-ml-3" onClick={passer}>Garder la version {INSTALLEE}</Button>
          <Button variant="primary" onClick={() => remplacer("/init/mise-a-jour?etat=recherche")}>Vérifier de nouveau</Button>
        </Actions>
      </CarteChoix>
    );

  return (
    <CarteChoix titre={`TWT Deploy ${NOUVELLE} est disponible`} texte="Rien n’est encore configuré : c’est le bon moment pour mettre à jour.">
      <Recapitulatif lignes={[{ libelle: "Installée", valeur: INSTALLEE }, { libelle: "Proposée", valeur: NOUVELLE }]} />
      <p className="mt-4 mb-0 text-sm text-pretty text-kumo-subtle">La console redémarrera, puis vous demandera un nouveau code.</p>
      <Actions>
        <Button variant="ghost" className="sm:mr-auto sm:-ml-3" onClick={passer}>Plus tard</Button>
        <Button variant="primary" onClick={() => remplacer("/init/mise-a-jour?etat=telechargement")}>Mettre à jour</Button>
      </Actions>
    </CarteChoix>
  );
}

function Recapitulatif({ lignes }: { lignes: { libelle: string; valeur: ReactNode }[] }) {
  return (
    <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
      {lignes.map((l) => (
        <div key={l.libelle} className="flex gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
          <dt className="w-28 shrink-0 text-kumo-subtle">{l.libelle}</dt>
          <dd className="m-0 min-w-0 flex-1 text-kumo-default">{l.valeur}</dd>
        </div>
      ))}
    </dl>
  );
}

/* ------------------------------------------------------------------------- Compte */

function CompteAdmin({ r, changer }: { r: Reponses; changer: (c: Partial<Reponses>) => void }) {
  const [v, setV] = useState({ identifiant: "", mdp: "", encore: "" });
  const [essaye, setEssaye] = useState(false);
  const erreurs = {
    identifiant: !v.identifiant.trim() ? "Choisissez un identifiant." : v.identifiant.includes(":") ? "Sans deux-points." : undefined,
    mdp: v.mdp.length < 8 ? "8 caractères au minimum." : new TextEncoder().encode(v.mdp).length > 72 ? "Trop long : 72 caractères au maximum, moins avec des accents." : undefined,
    encore: v.encore === v.mdp ? undefined : "Les deux mots de passe sont différents.",
  };
  const e = (m: string | undefined) => (essaye && m ? { error: m } : {});
  const creer = (ev: FormEvent) => {
    ev.preventDefault();
    setEssaye(true);
    if (Object.values(erreurs).some(Boolean)) return;
    changer({ identifiant: v.identifiant.trim() });
    aller("/init/usage");
  };
  return (
    <CarteChoix titre="Créez votre compte" texte="Il aura tous les droits. Vous pourrez en ajouter d’autres une fois dans la console.">
      <form className="flex flex-col gap-5" noValidate onSubmit={creer}>
        <Input label="Identifiant" placeholder={r.identifiant} value={v.identifiant} onChange={(x) => setV({ ...v, identifiant: x.target.value })} autoComplete="username" autoCapitalize="none" spellCheck={false} maxLength={256} {...e(erreurs.identifiant)} />
        <SensitiveInput label="Mot de passe" value={v.mdp} onValueChange={(x) => setV({ ...v, mdp: x })} autoComplete="new-password" {...(essaye && erreurs.mdp ? { error: erreurs.mdp } : { description: "8 caractères au minimum." })} />
        <SensitiveInput label="Le même, encore une fois" value={v.encore} onValueChange={(x) => setV({ ...v, encore: x })} autoComplete="new-password" {...e(erreurs.encore)} />
        <div className="-mt-5"><Actions><Button type="submit" variant="primary">Créer le compte</Button></Actions></div>
      </form>
    </CarteChoix>
  );
}

/* -------------------------------------------------------------------------- Usage */

function Usage({ etat, r, changer }: { etat: string | null; r: Reponses; changer: (c: Partial<Reponses>) => void }) {
  const choisir = (usage: Reponses["usage"]) => { changer({ usage }); aller(usage === "reseau" ? "/init/reseau" : "/init/verification"); };
  return (
    <CarteChoix titre="Que voulez-vous faire avec TWT Deploy ?">
      {etat === "reprise" && <Banner className="mb-5" title="Vous reprenez où vous en étiez" description="Votre compte est créé. Il reste à dire à TWT Deploy comment travailler." />}
      <ul className="m-0 flex list-none flex-col gap-2 p-0">
        <Choix icone={<Cadre><NetworkIcon size={18} /></Cadre>} titre="Installer des appareils par le réseau" texte="Ordinateurs et serveurs branchés au même réseau que ce serveur." surClic={() => choisir("reseau")} />
        {etat === "distance" && <Choix icone={<Cadre><TerminalWindowIcon size={18} /></Cadre>} titre="Configurer des serveurs déjà installés" texte="À distance, par SSH et Ansible. Rien à préparer sur votre réseau." surClic={() => choisir("distance")} />}
        <Choix icone={<Cadre><EyeIcon size={18} /></Cadre>} titre="Découvrir la console d’abord" texte="TWT Deploy ne touche pas au réseau tant que vous ne l’activez pas." choisi={r.usage === "decouvrir"} surClic={() => choisir("decouvrir")} />
      </ul>
    </CarteChoix>
  );
}

/* ------------------------------------------------------------------------- Réseau */

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;
const CIDR = /^(\d{1,3}\.){3}\d{1,3}\/\d{1,2}$/;
const PRISES: Record<string, string> = { eth0: "192.0.2.10", eth1: "198.51.100.10" };
const nombre = (ip: string) => ip.split(".").reduce((n, x) => n * 256 + Number(x), 0);

function Reseau({ etat, r, changer }: { etat: string | null; r: Reponses; changer: (c: Partial<Reponses>) => void }) {
  const [accord, setAccord] = useState(false);
  const [essaye, setEssaye] = useState(false);
  const [envoi, setEnvoi] = useState(false);
  const [recherche, setRecherche] = useState(false);
  // Ce refus n’existe que pour ce rôle : la maquette le choisit à l’ouverture.
  useEffect(() => { if (etat === "adresse-variable") changer({ role: "serveur" }); }, [etat]);
  const plusieurs = etat === "prises";
  const aucune = etat === "sans-prise";
  const serveur = r.role === "serveur";

  const dns = r.dns.split(" ").filter(Boolean);
  const erreurs = {
    debut: !IPV4.test(r.debut) ? "Exemple : 192.0.2.100" : undefined,
    fin: !IPV4.test(r.fin) ? "Exemple : 192.0.2.200" : IPV4.test(r.debut) && nombre(r.fin) < nombre(r.debut) ? "Elle doit venir après la première." : undefined,
    passerelle: r.passerelle && !IPV4.test(r.passerelle) ? "Exemple : 192.0.2.1, ou rien." : undefined,
    dns: dns.length > 3 ? "Trois serveurs au plus." : dns.some((x) => !IPV4.test(x)) ? "Exemple : 192.0.2.1" : undefined,
    accord: accord ? undefined : "Confirmez pour continuer.",
  };
  const prises = r.prises.length === 0 ? "Choisissez au moins une prise." : serveur && r.prises.length > 1 ? "Une seule prise quand TWT Deploy donne les adresses." : undefined;
  const portee = [r.acceptes, r.annonces].some((x) => x && !CIDR.test(x));
  const e = (m: string | undefined) => (essaye && m ? { error: m, "aria-invalid": true as const } : {});

  const continuer = (ev: FormEvent) => {
    ev.preventDefault();
    setEssaye(true);
    if (prises || portee || (serveur && Object.values(erreurs).some(Boolean))) return;
    setEnvoi(true);
    window.setTimeout(() => aller("/init/verification"), 600);
  };

  if (aucune)
    return (
      <CarteChoix titre="Ce serveur n’a pas d’adresse réseau" texte="TWT Deploy n’a trouvé aucune prise avec une adresse IPv4. Branchez le câble, donnez une adresse à ce serveur, puis relancez la recherche.">
        <Actions>
          <Button variant="ghost" className="sm:mr-auto sm:-ml-3" onClick={() => { changer({ usage: "decouvrir" }); aller("/init/verification"); }}>Continuer sans le réseau</Button>
          <Button variant="primary" loading={recherche} onClick={() => { setRecherche(true); window.setTimeout(() => remplacer("/init/reseau"), 1200); }}>Rechercher de nouveau</Button>
        </Actions>
      </CarteChoix>
    );

  return (
    <CarteChoix titre="Qui donne les adresses sur votre réseau ?" texte="Chez soi et dans la plupart des bureaux, c’est la box ou le routeur. Dans le doute, gardez ce choix.">
      {etat === "muet" && <SansReponse />}
      {etat === "change" && <Banner className="mb-5" variant="alert" title="L’adresse de ce serveur a changé" description="Rien n’a été appliqué. Vérifiez la prise réseau, puis continuez." />}
      {etat === "adresse-variable" && serveur && <Banner className="mb-5" variant="error" title="Donnez d’abord une adresse fixe à ce serveur" description="Il ne peut pas distribuer les adresses si la sienne peut changer. Réglez-la sur le serveur, ou laissez ce rôle à votre box." />}
      <form className="flex flex-col gap-6" noValidate onSubmit={continuer}>
        <Radio.Group aria-label="Qui donne les adresses sur votre réseau ?" appearance="card" value={r.role} onValueChange={(x) => changer({ role: x as RoleReseau })}>
          <Radio.Item value="proxy" label="Ma box ou mon routeur (conseillé)" description="Il garde ses réglages. TWT Deploy indique seulement aux appareils comment démarrer." />
          <Radio.Item value="externe" label="Un serveur DHCP déjà réglé pour le PXE" description="Il annonce lui-même TWT Deploy aux appareils. TWT Deploy envoie seulement les fichiers." />
          <Radio.Item value="serveur" label="TWT Deploy" description="Seulement s’il n’y a aucun autre serveur DHCP sur ce réseau." />
        </Radio.Group>

        {r.role === "externe" && (
          <div className="rounded-lg p-4 ring ring-kumo-hairline">
            <Details lignes={[{ libelle: "Adresse à annoncer dans votre DHCP", valeur: <Copiable valeur="192.0.2.10" /> }]} />
            <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">Les noms des fichiers de démarrage, selon le type d’appareil, sont dans la documentation.</p>
          </div>
        )}

        {serveur && (
          <>
            {etat !== "adresse-variable" && <Banner variant="alert" size="sm" icon={<WarningIcon size={16} weight="fill" />} title="Deux serveurs DHCP sur le même réseau provoquent des coupures. Désactivez d’abord celui de votre routeur." />}
            <div className="grid items-start gap-4 sm:grid-cols-2">
              <Input label="Première adresse à donner" className="font-mono" value={r.debut} onChange={(x) => changer({ debut: x.target.value.trim() })} {...e(erreurs.debut)} />
              <Input label="Dernière adresse à donner" className="font-mono" value={r.fin} onChange={(x) => changer({ fin: x.target.value.trim() })} {...e(erreurs.fin)} />
              <Input label="Passerelle" required={false} className="font-mono" value={r.passerelle} onChange={(x) => changer({ passerelle: x.target.value.trim() })} {...e(erreurs.passerelle)} />
              <Input label="Serveurs DNS" required={false} className="font-mono" value={r.dns} onChange={(x) => changer({ dns: x.target.value })} {...(essaye && erreurs.dns ? e(erreurs.dns) : { description: "Trois au plus, séparés par des espaces." })} />
            </div>
            <div>
              <Checkbox label="Je confirme que les autres serveurs DHCP de ce réseau seront désactivés" checked={accord} onCheckedChange={(x) => setAccord(Boolean(x))} />
              {essaye && erreurs.accord && <p className="mt-1.5 mb-0 text-sm text-kumo-danger">{erreurs.accord}</p>}
            </div>
          </>
        )}

        {plusieurs ? (
          <Checkbox.Group legend="Prises réseau du serveur à utiliser" description="Celles qui sont reliées aux appareils à installer." value={r.prises} allValues={Object.keys(PRISES)} onValueChange={(x) => changer({ prises: x })} {...(prises ? { error: prises } : {})}>
            {Object.entries(PRISES).map(([nom, ip]) => <Checkbox.Item key={nom} value={nom} label={`${nom}, adresse ${ip}`} />)}
          </Checkbox.Group>
        ) : (
          <p className="m-0 text-base text-pretty text-kumo-default">TWT Deploy répondra sur la prise <span className="donnee">eth0</span>, adresse <span className="donnee">192.0.2.10</span>. <span className="text-kumo-subtle">C’est la seule branchée.</span></p>
        )}

        {r.prises.length < 2 && !serveur && (
          <div className="-my-2">
            <Depliable titre="Limiter à une partie du réseau">
              <Input label="Adresses acceptées" required={false} placeholder="192.0.2.0/25" className="font-mono" value={r.acceptes} onChange={(x) => changer({ acceptes: x.target.value.trim() })} {...(r.acceptes && !CIDR.test(r.acceptes) ? { error: "Exemple : 192.0.2.0/25", "aria-invalid": true } : { description: "Vide : tout le réseau de la prise. L’adresse de ce serveur doit en faire partie." })} />
              {r.role === "proxy" && <Input label="Sous-réseau des annonces PXE" required={false} placeholder="192.0.2.0/25" className="font-mono" value={r.annonces} onChange={(x) => changer({ annonces: x.target.value.trim() })} {...(r.annonces && !CIDR.test(r.annonces) ? { error: "Exemple : 192.0.2.0/25", "aria-invalid": true } : { description: "À remplir seulement s’il diffère des adresses acceptées." })} />}
            </Depliable>
          </div>
        )}
        <div className="-mt-6"><Retour vers={() => aller("/init/usage")}><Button type="submit" variant="primary" loading={envoi}>Continuer</Button></Retour></div>
      </form>
    </CarteChoix>
  );
}

/* ------------------------------------------------------------------- Vérification */

function Verification({ etat, r, changer }: { etat: string | null; r: Reponses; changer: (c: Partial<Reponses>) => void }) {
  const [avance, setAvance] = useState(false);
  const [dossier, setDossier] = useState(false);
  const [envoi, setEnvoi] = useState(false);
  const reseau = r.usage === "reseau";
  const options = [r.dossier !== DOSSIER_IMPORT && "dossier des ISO", r.ansible && "Ansible", r.depot && "modèles depuis Git"].filter(Boolean).join(", ");

  const appliquer = () => {
    setEnvoi(true);
    window.setTimeout(() => {
      changerParc("vide");
      montrerSituations([reseau ? "arrivee" : "reseau-coupe"]);
      aller("/");
      annoncer("Configuration enregistrée", reseau ? "Le réseau s’active dès que tout est téléchargé." : "Vous êtes dans la console.");
    }, 900);
  };

  return (
    <CarteChoix titre="Vérifiez, puis appliquez" texte={reseau ? "TWT Deploy commencera à répondre aux appareils de votre réseau." : "Votre réseau ne change pas."}>
      {etat === "muet" && <SansReponse />}
      {etat === "change" && <Banner className="mb-5" variant="alert" title="Des réglages ont changé depuis l’étape précédente" description="Rien n’a été appliqué. Voici les valeurs à jour : relisez-les." />}
      <Recapitulatif
        lignes={[
          { libelle: "Usage", valeur: USAGES[r.usage] },
          ...(reseau ? [
            { libelle: "Adresses", valeur: r.role === "serveur" ? <>Données par TWT Deploy, de <span className="donnee">{r.debut}</span> à <span className="donnee">{r.fin}</span></> : r.role === "externe" ? "Données par votre serveur DHCP" : "Données par votre box ou routeur" },
            { libelle: r.prises.length > 1 ? "Prises" : "Prise", valeur: <span className="flex flex-col">{r.prises.map((p) => <span key={p}><span className="donnee">{p}</span>, <span className="donnee">{PRISES[p]}</span></span>)}</span> },
            { libelle: "À télécharger", valeur: <>Alpine Linux<span className="block text-sm text-pretty text-kumo-subtle">Le petit système qui identifie vos appareils. Le réseau s’active une fois ce fichier vérifié.</span></> },
          ] : [{ libelle: "Réseau", valeur: "Démarrage par le réseau désactivé" }]),
        ]}
      />

      <Collapsible.Root open={avance} onOpenChange={setAvance} className="mt-5">
        <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Options avancées{options ? ` : ${options}` : ""}</Button>} />
        <Collapsible.Panel>
          <p className="mt-1 mb-3 text-sm text-pretty text-kumo-subtle">Rien d’obligatoire. Tout se retrouve dans les réglages.</p>
          <div className="overflow-hidden rounded-xl ring ring-kumo-hairline">
            <Option titre="Dossier des fichiers ISO" texte={<span className="donnee">{r.dossier}</span>}><Button size="sm" variant="secondary" onClick={() => setDossier(true)}>Changer…</Button></Option>
            <Option titre="Ansible" texte="Configure les appareils après leur installation, avec vos propres recettes."><Switch aria-label="Ansible" checked={r.ansible} onCheckedChange={(v) => changer({ ansible: v })} /></Option>
            <Option titre="Modèles depuis Git" texte={r.depot ? <span className="break-all">{r.depot}</span> : "Si vos modèles d’installation sont déjà dans un dépôt."}>
              <span className="flex gap-1">
                {r.depot && <Button size="sm" variant="ghost" onClick={() => changer({ depot: "" })}>Retirer</Button>}
                <Button size="sm" variant="secondary" onClick={() => aller("/init/modeles")}>{r.depot ? "Modifier…" : "Relier…"}</Button>
              </span>
            </Option>
          </div>
        </Collapsible.Panel>
      </Collapsible.Root>
      <FenetreStockage ouvert={dossier} fermer={() => setDossier(false)} dossier={r.dossier} choisir={(d) => { changer({ dossier: d }); setDossier(false); }} />

      <Retour vers={() => aller(reseau ? "/init/reseau" : "/init/usage")}><Button variant="primary" loading={envoi} onClick={appliquer}>Appliquer et ouvrir la console</Button></Retour>
    </CarteChoix>
  );
}

function Option({ titre, texte, children }: { titre: string; texte: ReactNode; children: ReactNode }) {
  return (
    <div className="flex items-center gap-4 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
      <div className="min-w-0 flex-1">
        <div className="text-base font-medium text-kumo-default">{titre}</div>
        <div className="mt-0.5 text-sm text-pretty text-kumo-subtle">{texte}</div>
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

/* --------------------------------------------------------------- Modèles depuis Git */

type Depot = "libre" | "verification" | "trouve" | "plusieurs" | "aucun" | "prive";
const PROFILS = { "atelier/profil.json": "atelier/profil.json", "serveurs/profil.json": "serveurs/profil.json" };

function ModelesGit({ etat, r, changer }: { etat: string | null; r: Reponses; changer: (c: Partial<Reponses>) => void }) {
  const demande = (["prive", "plusieurs", "aucun"] as const).find((x) => x === etat);
  const [depot, setDepot] = useState(r.depot || (demande ? "https://git.exemple.test/equipe/modeles.git" : ""));
  const [resultat, setResultat] = useState<Depot>(demande ?? (r.depot ? "trouve" : "libre"));
  const [profil, setProfil] = useState("");
  const [entier, setEntier] = useState(false);
  const [branche, setBranche] = useState("main");
  const [chemin, setChemin] = useState("");
  const adresseOk = /^(https:\/\/|ssh:\/\/|git@)[^\s]+$/.test(depot) && !/^https:\/\/[^/]*@/.test(depot);
  const pret = resultat === "trouve" || (resultat === "plusieurs" && profil !== "") || (resultat === "aucun" && entier);

  // Le dépôt est lu : il ne manque qu’un choix, pas une nouvelle vérification.
  const lu = resultat === "plusieurs" || resultat === "aucun";

  const verifier = () => {
    setResultat("verification");
    window.setTimeout(() => setResultat("trouve"), 1500);
  };

  return (
    <CarteChoix titre="Reprendre vos modèles depuis Git" texte="TWT Deploy les importera une fois la configuration appliquée.">
      <form className="flex flex-col gap-5" noValidate onSubmit={(e) => { e.preventDefault(); if (pret) { changer({ depot }); aller("/init/verification"); } else if (adresseOk) verifier(); }}>
        <Input label="Adresse du dépôt" className="font-mono" placeholder="https://git.exemple.test/equipe/modeles.git" value={depot} onChange={(e) => { setDepot(e.target.value.trim()); setResultat("libre"); }} spellCheck={false} autoComplete="off"
          {...(depot && !adresseOk ? { error: "Une adresse HTTPS ou SSH, sans mot de passe dedans.", "aria-invalid": true } : { description: "HTTPS ou SSH, telle que votre hébergeur Git l’affiche." })} />

        {resultat === "verification" && <p className="m-0 flex items-center gap-3 text-base text-kumo-default" role="status"><Loader size={16} aria-hidden="true" />Le serveur lit le dépôt…</p>}
        {resultat === "trouve" && <p className="m-0 flex items-center gap-2 text-base text-kumo-default" role="status"><CheckCircleIcon size={18} weight="fill" className="shrink-0 text-kumo-success" />Le dépôt répond, un profil TWT Deploy a été trouvé.</p>}
        {resultat === "plusieurs" && (
          <Radio.Group legend="Ce dépôt contient plusieurs profils. Lequel utiliser ?" value={profil} onValueChange={(v) => setProfil(String(v))}>
            {Object.keys(PROFILS).map((p) => <Radio.Item key={p} value={p} label={p} />)}
          </Radio.Group>
        )}
        {resultat === "aucun" && (
          <div className="flex flex-col gap-4">
            <Banner variant="alert" title="Aucun profil TWT Deploy dans ce dépôt" description="Indiquez son emplacement dans les options ci-dessous, ou prenez le dépôt tel quel." />
            <Checkbox label="Utiliser le dépôt entier" checked={entier} onCheckedChange={(v) => setEntier(Boolean(v))} />
          </div>
        )}
        {resultat === "prive" && (
          <div>
            <Banner variant="error" title="Le serveur n’a pas accès à ce dépôt" description="S’il est privé, donnez-lui une clé de lecture. Être connecté à Git dans ce navigateur ne suffit pas." />
            <ol className="mt-4 mb-0 flex list-decimal flex-col gap-2 pl-5 text-base text-pretty text-kumo-default marker:text-kumo-subtle">
              <li>Préparez la clé SSH du serveur : <a href={lien("/init/modeles?etat=prive")} className="text-kumo-link">voir la documentation</a>.</li>
              <li>Ajoutez-la aux clés de déploiement du dépôt, en lecture seule.</li>
              <li>Remplacez l’adresse par celle en SSH.</li>
            </ol>
            <Button type="button" size="sm" variant="secondary" className="mt-4" onClick={() => { setDepot("git@git.exemple.test:equipe/modeles.git"); setResultat("libre"); }}>Utiliser l’adresse SSH</Button>
          </div>
        )}

        <div className="-my-1">
          <Depliable titre="Branche et emplacement du profil">
            <Input label="Branche" className="font-mono" value={branche} onChange={(e) => { setBranche(e.target.value.trim()); setResultat("libre"); }} />
            <Input label="Emplacement du profil" required={false} className="font-mono" placeholder="atelier/profil.json" value={chemin} onChange={(e) => { setChemin(e.target.value.trim()); setResultat("libre"); }} description="À remplir seulement s’il n’a pas été trouvé." />
          </Depliable>
        </div>
        <div className="-mt-5"><Retour vers={() => aller("/init/verification")}><Button type="submit" variant="primary" disabled={!pret && (!adresseOk || lu)} loading={resultat === "verification"}>{pret || lu ? "Utiliser ce dépôt" : "Vérifier le dépôt"}</Button></Retour></div>
      </form>
    </CarteChoix>
  );
}

/* --------------------------------------------------------------- Réinitialisation */

function Reinitialisation({ etat }: { etat: string | null }) {
  // La fin est annoncée par le serveur : la maquette la remplace par une minuterie.
  useEffect(() => {
    if (etat && etat !== "reconnexion") return;
    const m = window.setTimeout(() => remplacer(etat ? "/init/code" : "/init/reinitialisation?etat=reconnexion"), 5000);
    return () => window.clearTimeout(m);
  }, [etat]);

  if (etat === "interrompue" || etat === "reseau-actif") {
    const actif = etat === "reseau-actif";
    return (
      <CarteChoix titre="La réinitialisation s’est interrompue" texte={actif ? "Le démarrage par le réseau est encore actif : la configuration ne peut pas recommencer." : "Vos données sont effacées, mais d’anciens fichiers de démarrage sont peut-être restés. Vous pouvez reprendre la configuration."}>
        <p className="m-0 text-base text-pretty text-kumo-default">La cause est dans le journal du service <span className="donnee">pxe-tools-worker</span>, sur le serveur.</p>
        <Actions><Button variant="primary" onClick={() => remplacer(actif ? "/init/reinitialisation" : "/init/code")}>{actif ? "Vérifier de nouveau" : "Reprendre la configuration"}</Button></Actions>
      </CarteChoix>
    );
  }
  const coupe = etat === "reconnexion";
  return (
    <CarteChoix titre="TWT Deploy se réinitialise" texte="Gardez cette page ouverte. Elle demandera ensuite le code de configuration.">
      <div className="flex items-start gap-3 rounded-xl px-4 py-3.5 text-base text-kumo-default ring ring-kumo-hairline" role="status">
        <span className="flex h-6 items-center"><Loader size={16} aria-hidden="true" /></span>
        {coupe ? "La console redémarre. Cette page se reconnecte seule." : "Le serveur coupe le démarrage par le réseau et efface les fichiers de démarrage."}
      </div>
    </CarteChoix>
  );
}
