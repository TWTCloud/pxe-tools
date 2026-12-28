/**
 * Un modèle : d’abord ce qu’il fera, en clair, puis une page courte par sujet.
 * Un seul brouillon pour toutes les pages : le moteur enregistre le modèle en une fois.
 */
import { Banner, Button, Input, InputArea, LayerCard, LinkButton, Select, Switch, TableOfContents } from "@cloudflare/kumo";
import { CaretLeftIcon, CaretRightIcon, DownloadSimpleIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { Carte, Confirmation, EnTete, LogoFamille, Page, TitreBloc } from "../composants.tsx";
import { CATALOGUE, serieImage, type Modele } from "../donnees.ts";
import { annoncer, modifier, telecharger, useMaquette } from "../magasin.ts";
import { BLOCS, depuisJson, enJson, nombreModifies, partitionsDe, reglagesDe, refusAdresse, refusCartes, refusRecette, type Champ, type ReglagesModele } from "../recette.ts";
import { aller, lien } from "../route.ts";
import { EditeurDisques } from "./modele-disques.tsx";
import { EditeurReseau } from "./modele-reseau.tsx";
import { ChampsAcces, ChampsSysteme, FenetresModele, MenuModele, enErreur, erreursSaisie, sansImage, versionDe, type Fenetre, type Saisie } from "./modeles.tsx";

type Id = "general" | "compte" | "reseau" | "disques" | "langue" | "logiciels" | "demarrage" | "ansible" | "json";
type Brouillon = { v: Saisie; r: ReglagesModele };

const SUJETS: Record<Id, { titre: string; texte: string; groupe: "Essentiel" | "Avancé" }> = {
  general: { titre: "Nom et système", texte: "Ce que vous lirez dans la liste, et le système à installer.", groupe: "Essentiel" },
  compte: { titre: "Compte et accès", texte: "Le compte créé sur l’appareil, et la façon de s’y connecter.", groupe: "Essentiel" },
  reseau: { titre: "Réseau", texte: "L’adresse de l’appareil une fois installé.", groupe: "Essentiel" },
  disques: { titre: "Disques", texte: "Où installer Debian, et comment découper l’espace.", groupe: "Essentiel" },
  langue: { titre: "Langue, clavier et heure", texte: "Un champ vide garde la valeur d’origine, indiquée dessous.", groupe: "Avancé" },
  logiciels: { titre: "Logiciels et mises à jour", texte: "Un champ vide garde la valeur d’origine, indiquée dessous.", groupe: "Avancé" },
  demarrage: { titre: "Démarrage et fin d’installation", texte: "Un champ vide garde la valeur d’origine, indiquée dessous.", groupe: "Avancé" },
  ansible: { titre: "Playbook Ansible", texte: "Une suite de réglages qu’Ansible applique après l’installation.", groupe: "Avancé" },
  json: { titre: "Données brutes (JSON)", texte: "Les disques et le réseau tels que TWT Deploy les garde. Pour relire, copier ou coller une recette.", groupe: "Avancé" },
};

const sujetsDe = (m: Modele): Id[] =>
  m.historique ? ["general", "compte"] : m.famille === "debian" ? (Object.keys(SUJETS) as Id[]) : m.famille === "windows" ? (m.version.includes("Server") ? ["general", "ansible"] : ["general"]) : ["general", "compte"];

/** Gardés hors de la page : passer par une autre page de la console ne perd pas la saisie. */
const brouillons = new Map<string, Brouillon>();

const depart = (m: Modele): Brouillon => ({
  v: { nom: m.nom, famille: m.famille, version: m.famille === "debian" ? m.version : (m.version.match(/[\d.-]+$/)?.[0] ?? ""), edition: m.famille === "windows" ? m.resume.replace(/\.$/, "") : "", compte: m.compte, courriel: "", mdp: "", mdp2: "" },
  r: reglagesDe(m),
});

export function PageModele({ m, section }: { m: Modele; section: string | undefined }) {
  const { modeles, appareils, montrer } = useMaquette();
  const [b, setB] = useState(() => brouillons.get(m.id) ?? depart(m));
  const [essaye, setEssaye] = useState(false);
  const [fenetre, setFenetre] = useState<Fenetre>(null);
  const ids = sujetsDe(m);
  const actif = m.historique ? undefined : ids.find((x) => x === section);
  const change = JSON.stringify(b) !== JSON.stringify(depart(m));

  const garder = (suite: Brouillon) => { brouillons.set(m.id, suite); setB(suite); };
  const changer = (c: Partial<Saisie>) => garder({ ...b, v: { ...b.v, ...c } });
  const regler = (c: Partial<ReglagesModele>) => garder({ ...b, r: { ...b.r, ...c } });
  const abandonner = () => { brouillons.delete(m.id); setB(depart(m)); setEssaye(false); };

  const saisie = erreursSaisie(b.v, true, modeles.filter((x) => x.id !== m.id).map((x) => x.nom));
  const { r } = b;
  const cles = r.cles.split("\n").map((l) => l.trim()).filter(Boolean);
  const erreurCles = cles.every((l) => /^(ssh-(rsa|ed25519|dss)|ecdsa-sha2-[a-z0-9-]+) [A-Za-z0-9+/]+={0,2}( .*)?$/.test(l)) ? undefined : "Une clé publique par ligne. Elle commence par ssh-ed25519 ou ssh-rsa.";
  const erreurVariables = (() => {
    if (!r.variables.trim()) return undefined;
    try { const o: unknown = JSON.parse(r.variables); return o && typeof o === "object" && !Array.isArray(o) ? undefined : "Un objet JSON, entre accolades."; } catch { return "Ce texte n’est pas du JSON valide."; }
  })();
  const fautifs = ids.filter((id) => ({
    general: Boolean(saisie.nom || saisie.version || saisie.edition),
    compte: Boolean(saisie.compte || saisie.courriel || saisie.mdp || saisie.mdp2 || erreurCles),
    reseau: r.reseau === "fixe" ? Object.keys(refusAdresse(r.fixe)).length > 0 : r.reseau === "cartes" && refusCartes(r.cartes, r.principale).length > 0,
    disques: r.recette !== null && refusRecette(r.recette, appareils.find((a) => a.id === r.reference)).length > 0,
    ansible: Boolean(erreurVariables), langue: false, logiciels: false, demarrage: false, json: false,
  })[id]);
  const enregistrer = () => {
    setEssaye(true);
    if (fautifs.length > 0) return;
    const { surMesure: _avant, ...reste } = m;
    const disques = r.recette?.disques.length ?? 0;
    const resume = m.famille === "windows" ? `${b.v.edition}.` : m.famille !== "debian" ? m.resume : `${resumes(m, b).disques}, ${resumes(m, b).reseau.toLowerCase()}.`;
    const suite: Modele = {
      ...reste, nom: b.v.nom.trim(), version: versionDe(b.v), compte: m.famille === "debian" ? b.v.compte : m.famille === "windows" ? "" : m.famille === "proxmox" ? "root" : b.v.compte, resume, reglages: r, modifie: "à l’instant",
      ...(r.recette ? { surMesure: { disques, resume, preEffacement: r.recette.disques.some((d) => d.effacement !== "aucun"), reseau: [resumes(m, b).reseau] } } : {}),
    };
    modifier((e) => ({ modeles: e.modeles.map((x) => (x.id === m.id ? suite : x)) }));
    brouillons.delete(m.id);
    setB(depart(suite));
    setEssaye(false);
    annoncer("Modèle enregistré", "Il sera aussi envoyé dans le dépôt Git.");
  };

  const barre = (change || (essaye && fautifs.length > 0)) && (
    <div className="sticky bottom-0 z-10 border-t border-kumo-hairline bg-kumo-base px-4 py-3 md:px-8">
      <div className="mx-auto flex max-w-[1096px] flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <p role="status" className="m-0 min-w-0 text-base">
          {essaye && fautifs.length > 0 ? <>À corriger : {fautifs.map((id, i) => <span key={id}>{i > 0 && ", "}<a href={lien(`/systemes/modeles/${m.id}/${id}`)} className="text-kumo-link">{SUJETS[id].titre}</a></span>)}</> : "Modifications non enregistrées"}
        </p>
        <span className="ml-auto flex gap-2"><Button variant="ghost" onClick={abandonner}>Annuler</Button><Button variant="primary" onClick={enregistrer}>Enregistrer</Button></span>
      </div>
    </div>
  );

  if (!actif)
    return (
      <div className="flex shrink-0 grow flex-col">
        <Page className="flex-1 max-w-[860px]">
          <EnTete titre={m.nom} etiquette={<span className="flex items-center gap-2 text-base text-kumo-subtle"><LogoFamille id={m.famille} taille={18} />{m.version}</span>}
            texte={r.description || (m.famille === "debian" ? undefined : m.resume)} actions={<MenuModele m={m} ouvrir={setFenetre} modifierLien={false} />} />
          <BandeauModele m={m} />
          {(["Essentiel", "Avancé"] as const).map((groupe) => {
            const liste = ids.filter((id) => SUJETS[id].groupe === groupe);
            return liste.length > 0 && (
              <section key={groupe} className="mb-6">
                <TitreBloc>{groupe}</TitreBloc>
                <LayerCard><LayerCard.Primary className="gap-0 overflow-hidden p-0">
                  <ul className="m-0 list-none p-0">
                    {liste.map((id) => (
                      <li key={id} className="border-t border-kumo-hairline first:border-t-0">
                        {m.historique ? <div className="flex min-h-14 items-center px-4 py-2.5"><Ligne titre={SUJETS[id].titre} resume={resumes(m, b)[id]} /></div> : (
                          <a href={lien(`/systemes/modeles/${m.id}/${id}`)} className="flex min-h-14 items-center gap-4 px-4 py-2.5 text-kumo-default no-underline hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
                            <Ligne titre={SUJETS[id].titre} resume={resumes(m, b)[id]} />
                            <CaretRightIcon size={13} className="shrink-0 text-kumo-subtle" />
                          </a>
                        )}
                      </li>
                    ))}
                  </ul>
                </LayerCard.Primary></LayerCard>
              </section>
            );
          })}
        </Page>
        {barre}
        <FenetresModele m={m} fenetre={fenetre} fermer={() => setFenetre(null)} surSuppression={() => aller("/systemes/modeles")} />
      </div>
    );

  const sujet = SUJETS[actif];
  const montrees = essaye ? saisie : { ...saisie, mdp: b.v.mdp ? saisie.mdp : undefined, mdp2: b.v.mdp2 ? saisie.mdp2 : undefined };
  return (
    <div className="flex shrink-0 grow flex-col">
      <div className="mx-auto grid w-full max-w-[1160px] flex-1 items-start gap-x-14 px-4 py-6 md:px-8 md:py-8 xl:grid-cols-[minmax(0,792px)_220px]">
        <div className="min-w-0">
          <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
            <LinkButton href={lien(`/systemes/modeles/${m.id}`)} variant="ghost" size="sm" icon={CaretLeftIcon} className="-ml-2.5 max-w-full">Tout le modèle</LinkButton>
            {ids.length > 1 && <Select aria-label="Aller à un autre réglage du modèle" size="sm" className="xl:hidden" value={actif} onValueChange={(x) => aller(`/systemes/modeles/${m.id}/${x}`)} items={Object.fromEntries(ids.map((id) => [id, SUJETS[id].titre]))} />}
          </div>
          <EnTete titre={sujet.titre} texte={sujet.texte} />
          {actif === "general" && (
            <Colonne>
              <Input label="Nom du modèle" value={b.v.nom} onChange={(e) => changer({ nom: e.target.value })} {...enErreur(montrees.nom)} />
              <ChampsSysteme v={b.v} changer={changer} erreurs={montrees} fige />
              {m.famille === "debian" && (
                <>
                  <Input label="Description (facultatif)" value={r.description} maxLength={5000} onChange={(e) => regler({ description: e.target.value })} description="Pour vous y retrouver. Elle ne change rien à l’installation." />
                  <Input label="Version précise (facultatif)" placeholder={b.v.version.replace("Debian ", "") + ".8"} value={r.versionPrecise} onChange={(e) => regler({ versionPrecise: e.target.value.trim() })} description="Vide : la plus récente gardée sur ce serveur." />
                  <Input label="Nom d’appareil proposé (facultatif)" value={r.hote} onChange={(e) => regler({ hote: e.target.value.trim() })} description="Prérempli au moment d’installer, et modifiable." spellCheck={false} />
                  <Input label="Domaine (facultatif)" placeholder="atelier.example.com" value={r.domaine} onChange={(e) => regler({ domaine: e.target.value.trim() })} description="La fin du nom complet de l’appareil sur le réseau." spellCheck={false} />
                </>
              )}
            </Colonne>
          )}
          {actif === "compte" && (
            <Colonne>
              <ChampsAcces v={b.v} changer={changer} erreurs={montrees} garde />
              {m.famille === "debian" && (
                <>
                  <Input label="Nom affiché (facultatif)" value={r.nomComplet} onChange={(e) => regler({ nomComplet: e.target.value })} />
                  <Input label="Groupes du compte" className="font-mono" value={r.groupes} onChange={(e) => regler({ groupes: e.target.value })} description="« sudo » lui permet d’administrer l’appareil." spellCheck={false} />
                  <InputArea label="Clés SSH autorisées (facultatif)" className="font-mono" rows={4} maxLength={8192} value={r.cles} onChange={(e) => regler({ cles: e.target.value })} spellCheck={false} {...(erreurCles ? enErreur(erreurCles) : { description: "Pour se connecter à distance sans mot de passe. Une clé publique par ligne." })} />
                  <div className="flex items-center justify-between gap-6">
                    <div><div className="text-base font-medium">Autoriser le compte « root »</div><div className="mt-0.5 text-sm text-pretty text-kumo-subtle">Il a tous les droits. Il reçoit le même mot de passe que le compte de l’appareil.</div></div>
                    <span className="shrink-0"><Switch aria-label="Autoriser le compte root" checked={r.root} onCheckedChange={(root) => regler({ root })} /></span>
                  </div>
                </>
              )}
            </Colonne>
          )}
          {actif === "reseau" && <EditeurReseau r={r} changer={regler} />}
          {actif === "disques" && <EditeurDisques r={r} changer={regler} />}
          {(actif === "langue" || actif === "logiciels" || actif === "demarrage") && (
            <div className="flex flex-col gap-5">
              {BLOCS[actif].map((bloc) => (
                <Carte key={bloc.titre} titre={bloc.titre}>
                  {bloc.texte && <p className="mt-0 mb-4 text-sm text-pretty text-kumo-subtle">{bloc.texte}</p>}
                  <div className="grid items-start gap-x-6 gap-y-5 sm:grid-cols-2">
                    {bloc.champs.map((c) => <ChampOption key={c.cle} c={c} valeur={r.options[c.cle] ?? ""} changer={(x) => regler({ options: { ...r.options, [c.cle]: x } })} />)}
                  </div>
                </Carte>
              ))}
            </div>
          )}
          {actif === "ansible" && <ChampsPlaybook r={r} changer={regler} erreur={erreurVariables} windows={m.famille === "windows"} profil={montrer.includes("playbook-attente") ? "attente" : montrer.includes("ansible") ? "pret" : "local"} />}
          {actif === "json" && <DonneesBrutes r={r} changer={regler} />}
        </div>
        {ids.length > 1 && (
          <nav aria-label="Réglages du modèle" className="sticky top-8 max-xl:hidden">
            <TableOfContents><TableOfContents.List>
              {(["Essentiel", "Avancé"] as const).filter((g) => ids.some((id) => SUJETS[id].groupe === g)).map((g) => (
                <TableOfContents.Group key={g} label={g}>
                  {ids.filter((id) => SUJETS[id].groupe === g).map((id) => <TableOfContents.Item key={id} active={id === actif} href={lien(`/systemes/modeles/${m.id}/${id}`)}>{SUJETS[id].titre}</TableOfContents.Item>)}
                </TableOfContents.Group>
              ))}
            </TableOfContents.List></TableOfContents>
          </nav>
        )}
      </div>
      {barre}
    </div>
  );
}

const Ligne = ({ titre, resume }: { titre: string; resume: string }) => (
  <span className="min-w-0 flex-1 sm:flex sm:items-baseline sm:gap-4">
    <span className="block text-base font-medium sm:w-56 sm:shrink-0">{titre}</span>
    <span className="block text-base text-pretty text-kumo-subtle">{resume}</span>
  </span>
);

const Colonne = ({ children }: { children: ReactNode }) => <LayerCard><LayerCard.Primary className="p-4"><div className="flex max-w-[560px] flex-col gap-5">{children}</div></LayerCard.Primary></LayerCard>;

const pluriel = (n: number, un: string, plusieurs: string) => `${n} ${n > 1 ? plusieurs : un}`;

/** Chaque sujet en quelques mots : la page d’un modèle dit ce qu’il fera sans l’ouvrir. */
function resumes(m: Modele, { v, r }: Brouillon): Record<Id, string> {
  const cles = r.cles.split("\n").filter((l) => l.trim()).length;
  const modifies = (n: number) => (n === 0 ? "Valeurs d’origine" : pluriel(n, "réglage modifié", "réglages modifiés"));
  const actives = r.cartes.filter((c) => c.mode !== "disabled").length;
  return {
    general: m.famille === "windows" ? v.edition : versionDe(v),
    compte: [`Compte « ${m.famille === "proxmox" ? "root" : v.compte} »`, m.famille === "debian" && cles > 0 && pluriel(cles, "clé SSH", "clés SSH"), m.famille === "debian" && (r.root ? "root autorisé" : "root fermé")].filter(Boolean).join(", "),
    reseau: r.reseau === "dhcp" ? "Adresse automatique (DHCP)" : r.reseau === "fixe" ? `Adresse fixe ${r.fixe.ip || "à compléter"}` : `${pluriel(r.cartes.length, "carte réglée", "cartes réglées")}, ${pluriel(actives, "active", "actives")}`,
    disques: r.recette ? `Sur mesure : ${pluriel(r.recette.disques.length, "disque", "disques")}, ${pluriel(partitionsDe(r.recette).length, "partition", "partitions")}` : "Disque entier",
    langue: modifies(nombreModifies("langue", r.options)), logiciels: modifies(nombreModifies("logiciels", r.options)), demarrage: modifies(nombreModifies("demarrage", r.options)),
    ansible: r.playbook || "Aucun",
    json: "Pour relire ou coller une recette",
  };
}

/* -------------------------------------------------------------------- Bandeau */

/** Un seul à la fois : le conflit d’abord, car il bloque aussi la publication. */
function BandeauModele({ m }: { m: Modele }) {
  const { images, montrer } = useMaquette();
  const [choix, setChoix] = useState<"serveur" | "git" | null>(null);
  const [regle, setRegle] = useState(false);
  if (m.historique) return <Banner className="mb-6" variant="alert" title="Ce modèle vient d’une ancienne version de TWT Deploy" description="Il reste lisible, mais ne se modifie plus et n’installe plus rien. Créez-en un nouveau." />;
  if (montrer.includes("git-conflit") && m.id === "standard" && !regle)
    return (
      <>
        <Banner className="mb-6" variant="alert" title="Ce modèle a changé des deux côtés" description={<>Il a été modifié ici et dans le dépôt Git depuis la dernière synchronisation. Choisissez la version à garder : l’autre sera perdue.<span className="mt-3 flex flex-wrap gap-2"><Button size="sm" variant="secondary" onClick={() => setChoix("serveur")}>Garder celle d’ici…</Button><Button size="sm" variant="secondary" onClick={() => setChoix("git")}>Prendre celle de Git…</Button></span></>} />
        <Confirmation ouvert={choix !== null} fermer={() => setChoix(null)} danger titre={choix === "git" ? "Prendre la version de Git ?" : "Garder la version de ce serveur ?"} action={choix === "git" ? "Remplacer celle d’ici" : "Remplacer celle de Git"}
          texte={choix === "git" ? "Les modifications faites dans cette console sont remplacées par celles du dépôt." : "Les modifications faites dans le dépôt sont remplacées par celles de cette console."}
          surAction={() => { setRegle(true); annoncer(choix === "git" ? "Récupération demandée" : "Publication demandée", m.nom, "info"); }} />
      </>
    );
  if (sansImage(m, images)) {
    const e = CATALOGUE.find((x) => x.famille === m.famille);
    const version = e && [e.recommandee, ...e.autres].find((x) => m.famille !== "debian" || serieImage({ famille: "debian", version: x.version }) === m.version);
    const enCours = images.find((i) => i.famille === m.famille && ["attente", "telechargement"].includes(i.etat) && (m.famille !== "debian" || serieImage(i) === m.version));
    const lancer = (architecture: string) => version && telecharger({ id: `${m.famille}-${version.version}${architecture.startsWith("ARM") ? "-arm64" : ""}`, famille: m.famille, version: version.version, architecture, taille: "", etat: "attente", progres: 0, ajoutee: "à l’instant", utilisations: 0 });
    if (enCours) return <Banner className="mb-6" title={`${m.version} est en cours de téléchargement`} description="Le modèle pourra servir dès qu’il sera prêt." />;
    return (
      <Banner className="mb-6" variant="alert" title={`Aucune image de ${m.version} n’est prête sur ce serveur`} description={<>Le modèle ne peut rien installer sans elle.{version ? <span className="mt-3 flex flex-wrap gap-2">
          <Button size="sm" variant="secondary" icon={DownloadSimpleIcon} onClick={() => lancer("Intel / AMD 64 bits")}>Télécharger {version.version}, Intel / AMD</Button>
          <Button size="sm" variant="secondary" icon={DownloadSimpleIcon} onClick={() => lancer("ARM 64 bits")}>{version.version}, ARM</Button>
        </span> : <span className="mt-3 flex"><LinkButton size="sm" variant="secondary" href={lien("/systemes/catalogue")}>Ouvrir le catalogue</LinkButton></span>}</>} />
    );
  }
  return null;
}

/* --------------------------------------------------------------------- Champs */

function ChampOption({ c, valeur, changer }: { c: Champ; valeur: string; changer: (v: string) => void }) {
  const origine = `D’origine : ${c.defaut}.`;
  const aide = c.aide ? `${c.aide}${/[.!?]$/.test(c.aide) ? "" : "."} ${origine}` : origine;
  if (c.type === "oui-non" || c.type === "choix") {
    const choix = c.type === "oui-non" ? { oui: "Oui", non: "Non" } : c.choix ?? {};
    return <Select label={c.libelle} className="w-full" value={valeur} onValueChange={(x) => changer(String(x))} items={{ "": `D’origine (${c.defaut})`, ...choix }} {...(c.aide ? { description: c.aide } : {})} />;
  }
  if (c.type === "long") return <div className="sm:col-span-2"><InputArea label={c.libelle} className="font-mono" rows={3} value={valeur} onChange={(e) => changer(e.target.value)} description={aide} spellCheck={false} /></div>;
  return <Input label={c.libelle} value={valeur} onChange={(e) => changer(e.target.value)} description={aide} spellCheck={false} autoCapitalize="none" />;
}

const PLAYBOOKS = ["serveur-web", "sauvegarde", "poste-atelier"];

function ChampsPlaybook({ r, changer, erreur, windows, profil }: { r: ReglagesModele; changer: (c: Partial<ReglagesModele>) => void; erreur: string | undefined; windows: boolean; profil: "local" | "pret" | "attente" }) {
  const items = { "": "Aucun", ...Object.fromEntries(PLAYBOOKS.map((p) => [p, p])), ...(r.playbook && !PLAYBOOKS.includes(r.playbook) ? { [r.playbook]: `${r.playbook}, absent du dépôt actuel` } : {}) };
  return (
    <Colonne>
      {profil === "local" ? <Input label="Playbook (facultatif)" className="font-mono" placeholder="serveur-web" value={r.playbook} onChange={(e) => changer({ playbook: e.target.value.trim() })} spellCheck={false}
        {...(/^[a-z0-9_-]*$/i.test(r.playbook) ? { description: "Le nom du fichier dans le dossier « playbooks », sans son extension." } : { error: "Lettres, chiffres et tirets seulement.", "aria-invalid": true })} />
        : <Select label="Playbook" className="w-full" value={r.playbook} disabled={profil === "attente"} onValueChange={(x) => changer({ playbook: String(x) })} items={items} description={profil === "attente" ? "La liste arrivera quand TWT Deploy aura vérifié le dépôt Git." : "Ceux du dépôt Git validé dans les réglages."} />}
      <InputArea label="Variables (facultatif)" className="font-mono" rows={5} maxLength={8192} placeholder={'{ "fuseau": "Europe/Paris" }'} value={r.variables} onChange={(e) => changer({ variables: e.target.value })} spellCheck={false} {...(erreur ? enErreur(erreur) : { description: "Des valeurs transmises au playbook, en JSON. N’y mettez pas de mot de passe : utilisez le coffre Ansible." })} />
      {windows && <p className="m-0 text-sm text-pretty text-kumo-subtle">Seulement si Windows Server s’installe avec l’option « Tout préparer ». Au premier démarrage, il n’ouvre l’accès à distance (SSH) qu’à TWT Deploy.</p>}
      <a href={lien("/reglages/ansible")} className="self-start text-base text-kumo-link">Régler le dépôt Git et Ansible</a>
    </Colonne>
  );
}

const PLANS = { partition_recipe: "Disques, partitions, LVM et RAID", network_plan: "Cartes réseau", disk_constraints: "Numéro de série exigé, par disque", wipe_plan: "Effacement avant installation, par disque" };

function DonneesBrutes({ r, changer }: { r: ReglagesModele; changer: (c: Partial<ReglagesModele>) => void }) {
  return (
    <div className="flex flex-col gap-5">
      {(Object.keys(PLANS) as (keyof typeof PLANS)[]).map((cle) => {
        const actuel = enJson(r)[cle];
        const texte = actuel ? JSON.stringify(actuel, null, 2) : "";
        // La clé remet le champ à jour quand le même réglage change depuis une autre page.
        return <Plan key={`${cle}${texte}`} titre={PLANS[cle]} depart={texte} bloque={!r.recette && (cle === "disk_constraints" || cle === "wipe_plan")} appliquer={(plan) => changer(depuisJson(cle, plan, r))} />;
      })}
    </div>
  );
}

function Plan({ titre, depart: initial, bloque, appliquer }: { titre: string; depart: string; bloque: boolean; appliquer: (plan: Record<string, unknown> | null) => void }) {
  const [texte, setTexte] = useState(initial);
  let plan: Record<string, unknown> | null = null;
  let erreur: string | undefined;
  if (texte.trim()) {
    try { const o: unknown = JSON.parse(texte); if (o && typeof o === "object" && !Array.isArray(o)) plan = o as Record<string, unknown>; else erreur = "Un objet JSON, entre accolades."; } catch { erreur = "Ce texte n’est pas du JSON valide."; }
    if (texte.length > 24 * 1024) erreur = "24 Ko au plus.";
  }
  return (
    <Carte titre={titre} commande={<Button size="sm" variant="secondary" disabled={texte === initial || Boolean(erreur)} onClick={() => appliquer(plan)}>Appliquer</Button>}>
      <InputArea aria-label={titre} className="w-full font-mono text-sm" rows={Math.min(12, Math.max(3, initial.split("\n").length))} disabled={bloque} placeholder={bloque ? "Choisissez d’abord des disques sur mesure." : "Vide : rien de particulier."} value={texte} onChange={(e) => setTexte(e.target.value)} spellCheck={false} {...enErreur(erreur)} />
    </Carte>
  );
}
