/**
 * Un modèle : l’essentiel, puis une page courte par sujet pour les réglages Debian.
 * Un seul brouillon pour toutes les pages ; seuls les réglages changés partent au serveur.
 */
import { source } from "@donnees";
import { Banner, Button, Input, InputArea, LayerCard, LayerDialog, LinkButton, Loader } from "@cloudflare/kumo";
import { CaretLeftIcon, CaretRightIcon, DownloadSimpleIcon, GitBranchIcon } from "@phosphor-icons/react";
import { useCallback, useMemo, useState, type ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { ChampReglage, ChoixModeles, FicheModele, ReglagesDebian } from "../api/types.ts";
import { Carte, Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { ChampLibre, ChampVersion, ChampsAcces, ChampsPlaybook, enErreur, type Refus } from "../modeles/champs.tsx";
import { EditeurDisques } from "../modeles/disques.tsx";
import { Echec, Exporter, useEnvoi } from "../modeles/fenetres.tsx";
import { ecrireRecette, ecrireReseau, lirePlan, lireRecette, lireReseau, type Plan, type Recette } from "../modeles/recette.ts";
import { EditeurReseau } from "../modeles/reseau.tsx";
import { confirmation, debian, familleModele, modification, nomFamille, saisieDe, type Saisie } from "../modeles/saisie.ts";
import { lien } from "../route.ts";
import { utiliseKickstart } from "../systemes.ts";

const PLANS: Record<Plan, string> = {
  partition_recipe: "Disques, partitions, LVM et RAID",
  network_plan: "Cartes réseau",
  disk_constraints: "Numéro de série exigé, par disque",
  wipe_plan: "Effacement avant installation, par disque",
};

export function PageModele({ id, section }: { id: string; section: string | undefined }) {
  const { donnees: fiche, erreur } = useLecture(useCallback(() => source.ficheModele(id), [id]));
  const { donnees: choix, erreur: erreurChoix } = useLecture(source.choixModeles);
  const reglable = Boolean(fiche?.editable && debian(fiche));
  const { donnees: reglages, erreur: erreurReglages } = useLecture(useMemo(() => (reglable ? () => source.reglagesModele(id) : null), [id, reglable]));

  const echec = erreur ?? erreurChoix ?? erreurReglages;
  if (!fiche || !choix || (reglable && !reglages))
    return (
      <Page>
        <Retour />
        {echec ? <Banner variant="error" title="Le modèle n’a pas pu être lu" description={echec.message} /> : <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>}
      </Page>
    );
  return <Contenu fiche={fiche} choix={choix} reglages={reglable ? reglages : undefined} section={section} />;
}

const Retour = ({ href = "/systemes/modeles", libelle = "Tous les modèles" }: { href?: string; libelle?: string }) => (
  <LinkButton href={lien(href)} variant="ghost" size="sm" icon={CaretLeftIcon} className="mb-4 -ml-2.5">{libelle}</LinkButton>
);

interface Sujet {
  id: string;
  titre: string;
  groupe: "Essentiel" | "Avancé";
  resume: string;
}

const remplis = (champs: ChampReglage[]) => champs.filter((c) => c.value).length;

/** Chaque sujet en quelques mots : la page d’un modèle dit ce qu’il fera sans l’ouvrir. */
export function sujetsDe(fiche: FicheModele, reglages: ReglagesDebian, valeur: (cle: string, origine: string) => string): Sujet[] {
  const modifies = (n: number) => (n === 0 ? "Valeurs d’origine" : n > 1 ? `${n} réglages renseignés` : "1 réglage renseigné");
  const groupe = (id: string) => reglages.groups.find((g) => g.id === id);
  const reseau = valeur("network_plan", reglages.network_plan) ? "Cartes réglées une par une" : valeur("network_mode", groupe("network")?.fields.find((c) => c.key === "network_mode")?.value ?? "") === "static" ? "Adresse fixe" : "Adresse automatique (DHCP)";
  return [
    { id: "general", titre: "Nom, compte et accès", groupe: "Essentiel", resume: `Compte « ${fiche.login} »` },
    { id: "disks", titre: "Disques", groupe: "Essentiel", resume: valeur("partition_mode", reglages.partition_mode) === "custom" ? "Sur mesure" : "Disque entier" },
    { id: "network", titre: "Réseau", groupe: "Essentiel", resume: reseau },
    ...reglages.groups.filter((g) => g.id !== "network").map((g): Sujet => ({ id: g.id, titre: g.title, groupe: g.id === "system" ? "Essentiel" : "Avancé", resume: modifies(remplis(g.fields)) })),
    { id: "json", titre: "Données brutes (JSON)", groupe: "Avancé", resume: "Pour relire ou coller une recette" },
  ];
}

function Contenu({ fiche, choix, reglages, section }: { fiche: FicheModele; choix: ChoixModeles; reglages: ReglagesDebian | undefined; section: string | undefined }) {
  const { id } = fiche;
  const [saisie, setSaisie] = useState<Saisie | null>(null);
  const [champs, setChamps] = useState<Record<string, string>>({});
  const [exporte, setExporte] = useState(false);
  const { envoi, refus, message, envoyer, refuser } = useEnvoi();

  const v = saisie ?? saisieDe(fiche);
  const changer = (c: Partial<Saisie>) => setSaisie({ ...v, ...c });
  const regler = (c: Record<string, string>) => setChamps((avant) => ({ ...avant, ...c }));
  const valeur = (cle: string, origine: string) => champs[cle] ?? origine;
  const change = saisie !== null || Object.keys(champs).length > 0;
  const editionServeur = choix.editions.find((e) => e.value === v.version)?.server ?? (v.version === fiche.version && Boolean(fiche.edition?.server));

  const abandonner = () => {
    setSaisie(null);
    setChamps({});
    refuser({});
  };
  const enregistrer = () => {
    const confirme = saisie && confirmation(saisie, false);
    if (confirme) return refuser({ confirm: confirme });
    envoyer(async () => {
      if (saisie) {
        await source.modifierModele(id, modification(saisie, fiche, editionServeur));
        setSaisie(null);
        invalider();
      }
      if (Object.keys(champs).length > 0) {
        await source.reglerModele(id, champs);
        setChamps({});
        invalider();
      }
      annoncer("Modèle enregistré", fiche.git.configured ? "Il sera aussi envoyé dans le dépôt Git." : undefined);
    });
  };
  const choisirReference = (appareil: string) => envoyer(async () => {
    await source.reglerModele(id, { based_on_machine_id: appareil });
    invalider();
  });

  const sujets = reglages ? sujetsDe(fiche, reglages, valeur) : [];
  const actif = sujets.find((s) => s.id === section);

  const barre = (change || message) && (
    <div className="sticky bottom-0 z-10 border-t border-kumo-hairline bg-kumo-base px-4 py-3 md:px-8">
      <div className="mx-auto flex max-w-[860px] flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <div className="min-w-0">{message ? <Echec message={message} /> : <p role="status" className="m-0 text-base">Modifications non enregistrées</p>}</div>
        <span className="ml-auto flex gap-2">
          <Button variant="ghost" disabled={envoi} onClick={abandonner}>Annuler</Button>
          <Button variant="primary" disabled={envoi || !change} onClick={enregistrer}>Enregistrer</Button>
        </span>
      </div>
    </div>
  );

  const general = <General fiche={fiche} choix={choix} v={v} changer={changer} refus={refus} editionServeur={editionServeur} />;

  return (
    <div className="flex shrink-0 grow flex-col">
      <Page className="flex-1 max-w-[860px]">
        {actif ? <Retour href={`/systemes/modeles/${id}`} libelle="Tout le modèle" /> : <Retour />}
        {actif ? <EnTete titre={actif.titre} texte="Un champ vide garde la valeur d’origine, indiquée dessous." /> : (
          <EnTete
            titre={fiche.name}
            etiquette={<span className="flex items-center gap-2 text-base text-kumo-subtle"><LogoFamille id={familleModele(fiche.family)} taille={18} />{[nomFamille(fiche.family), fiche.edition?.label ?? fiche.version].filter(Boolean).join(" · ")}</span>}
            texte={fiche.description || undefined}
            actions={(
              <>
                {fiche.git.configured && !fiche.git.conflict && <Button variant="ghost" icon={GitBranchIcon} disabled={change} onClick={() => void executer(source.publierModele(id), "Publication demandée", "Son résultat apparaît dans Activité.")}>Publier dans Git</Button>}
                <Button variant="secondary" icon={DownloadSimpleIcon} disabled={change} onClick={() => setExporte(true)}>Exporter</Button>
              </>
            )}
          />
        )}
        {!actif && <Bandeau fiche={fiche} />}
        {!actif && fiche.editable && !fiche.git.conflict && fiche.media && <SansMedia media={fiche.media} />}

        {!fiche.editable ? null : !reglages ? general : !actif ? <Sommaire id={id} sujets={sujets} /> : (
          <>
            {actif.id === "general" && general}
            {actif.id === "disks" && <Disques id={id} reglages={reglages} valeur={valeur} regler={regler} choisirReference={choisirReference} />}
            {actif.id === "json" && <Brut reglages={reglages} valeur={valeur} regler={regler} refus={refus} />}
            {reglages.groups.filter((g) => g.id === actif.id).map((g) => (
              <LayerCard key={g.id} className="mb-5">
                <LayerCard.Primary className="p-4">
                  <div className="grid items-start gap-x-6 gap-y-5 sm:grid-cols-2">
                    {g.fields.map((c) => <ChampLibre key={c.key} c={c} valeur={valeur(c.key, c.value)} changer={(x) => regler({ [c.key]: x })} erreur={refus[c.key]} />)}
                  </div>
                </LayerCard.Primary>
              </LayerCard>
            ))}
            {actif.id === "network" && <Cartes id={id} reglages={reglages} valeur={valeur} regler={regler} choisirReference={choisirReference} />}
          </>
        )}
      </Page>
      {barre}
      <LayerDialog.Root open={exporte} onOpenChange={setExporte}>{exporte && <Exporter id={id} nom={fiche.name} />}</LayerDialog.Root>
    </div>
  );
}

function General({ fiche, choix, v, changer, refus, editionServeur }: { fiche: FicheModele; choix: ChoixModeles; v: Saisie; changer: (c: Partial<Saisie>) => void; refus: Refus; editionServeur: boolean }) {
  const kickstart = utiliseKickstart(fiche.family);
  const playbook = choix.ansible && fiche.ansible && (debian(fiche) || kickstart || (fiche.family === "windows" && editionServeur));
  return (
    <LayerCard>
      <LayerCard.Primary className="p-4">
        <div className="flex max-w-[560px] flex-col gap-5">
          <Input label="Nom du modèle" maxLength={100} value={v.nom} onChange={(e) => changer({ nom: e.target.value })} {...enErreur(refus.name)} />
          {debian(fiche) && <Input label="Description (facultatif)" maxLength={5000} value={v.description} onChange={(e) => changer({ description: e.target.value })} {...(refus.description ? enErreur(refus.description) : { description: "Pour vous y retrouver. Elle ne change rien à l’installation." })} />}
          {!debian(fiche) && <ChampVersion v={v} changer={changer} refus={refus} choix={choix} creation={false} edition={fiche.edition} />}
          <ChampsAcces v={v} changer={changer} refus={refus} garde={fiche.has_password} />
          {kickstart && <InputArea label="Clés SSH publiques" className="font-mono" rows={3} maxLength={8192} value={v.cles}
            onChange={(e) => changer({ cles: e.target.value })} spellCheck={false} description="Une clé par ligne." {...enErreur(refus.admin_user_pubkeys)} />}
          {playbook && choix.ansible && <ChampsPlaybook v={v} changer={changer} refus={refus} ansible={choix.ansible} />}
        </div>
      </LayerCard.Primary>
    </LayerCard>
  );
}

function Sommaire({ id, sujets }: { id: string; sujets: Sujet[] }) {
  return (["Essentiel", "Avancé"] as const).map((groupe) => (
    <section key={groupe} className="mb-6">
      <h2 className="mt-0 mb-2 text-sm font-medium text-kumo-subtle">{groupe}</h2>
      <LayerCard>
        <LayerCard.Primary className="gap-0 overflow-hidden p-0">
          <ul className="m-0 list-none p-0">
            {sujets.filter((s) => s.groupe === groupe).map((s) => (
              <li key={s.id} className="border-t border-kumo-hairline first:border-t-0">
                <a href={lien(`/systemes/modeles/${id}/${s.id}`)} className="flex min-h-14 items-center gap-4 px-4 py-2.5 text-kumo-default no-underline hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
                  <span className="min-w-0 flex-1 sm:flex sm:items-baseline sm:gap-4">
                    <span className="block text-base font-medium sm:w-56 sm:shrink-0">{s.titre}</span>
                    <span className="block text-base text-pretty text-kumo-subtle">{s.resume}</span>
                  </span>
                  <CaretRightIcon size={13} className="shrink-0 text-kumo-subtle" />
                </a>
              </li>
            ))}
          </ul>
        </LayerCard.Primary>
      </LayerCard>
    </section>
  ));
}

/** Un seul à la fois : le conflit d’abord, car il bloque aussi la publication. */
export function SansMedia({ media }: { media: NonNullable<FicheModele["media"]> }) {
  const moi = useMoi();
  return (
    <Banner className="mb-6" variant="alert"
      title={media.ready ? "Il manque une image pour certains appareils" : "Aucune image de ce modèle n’est prête sur le serveur"}
      description={<>
        {media.ready ? "Le modèle s’installe déjà, mais pas sur toutes les architectures." : "Il ne peut pas être installé tant que son système n’est pas téléchargé."}
        <span className="mt-3 flex flex-wrap gap-2">
          {peut(moi, "images.write") && media.missing.map((m) => (
            <Button key={m.image} size="sm" variant="secondary" onClick={() => void executer(source.choisirImages([m.image]), "Téléchargement demandé", "Son avancement apparaît dans Systèmes.")}>Télécharger {m.version} · {m.arch}</Button>
          ))}
          <LinkButton href={lien("/systemes/catalogue")} size="sm" variant="ghost">Ouvrir le catalogue</LinkButton>
        </span>
      </>} />
  );
}

function Bandeau({ fiche }: { fiche: FicheModele }) {
  const [choix, setChoix] = useState<"keep" | "overwrite" | null>(null);
  const { conflict } = fiche.git;
  if (!fiche.editable) return <Banner className="mb-6" variant="alert" title="Ce modèle vient d’une ancienne version de TWT Deploy" description="Il reste dans la liste et s’exporte, mais ne se modifie plus. Créez-en un nouveau." />;
  if (conflict)
    return (
      <>
        <Banner className="mb-6" variant="alert" title="Ce modèle a changé des deux côtés" description={<>Il a été modifié ici et dans le dépôt Git depuis la dernière synchronisation. Choisissez la version à garder : l’autre sera perdue.<span className="mt-3 flex flex-wrap gap-2"><Button size="sm" variant="secondary" onClick={() => setChoix("overwrite")}>Garder celle d’ici…</Button><Button size="sm" variant="secondary" onClick={() => setChoix("keep")}>Prendre celle de Git…</Button></span></>} />
        <Confirmation ouvert={choix !== null} fermer={() => setChoix(null)} danger
          titre={choix === "keep" ? "Prendre la version de Git ?" : "Garder la version de ce serveur ?"}
          action={choix === "keep" ? "Remplacer celle d’ici" : "Remplacer celle de Git"}
          texte={choix === "keep" ? "Les modifications faites dans cette console sont remplacées par celles du dépôt." : "Les modifications faites dans le dépôt sont remplacées par celles de cette console."}
          surAction={() => source.resoudreModele(fiche.id, choix ?? "keep", conflict).then(() => {
            annoncer(choix === "keep" ? "Récupération demandée" : "Publication demandée", fiche.name, "info");
            invalider();
          })} />
      </>
    );
  return null;
}

interface PropsPlans {
  reglages: ReglagesDebian;
  valeur: (cle: string, origine: string) => string;
  regler: (c: Record<string, string>) => void;
}

/** Un plan écrit à la main et illisible ne doit ni planter l’écran ni être écrasé par l’éditeur. */
function essayer<T>(lire: () => T): { lu: T } | null {
  try {
    return { lu: lire() };
  } catch {
    return null;
  }
}

const Illisible = ({ id }: { id: string }) => (
  <Banner variant="alert" title="Le texte JSON enregistré ne se lit pas" description={<>Corrigez-le dans <a href={lien(`/systemes/modeles/${id}/json`)} className="text-kumo-link">Données brutes</a> pour retrouver l’éditeur.</>} />
);

function Disques({ id, reglages, valeur, regler, choisirReference }: PropsPlans & { id: string; choisirReference: (id: string) => void }) {
  const texte = (cle: "partition_recipe" | "disk_constraints" | "wipe_plan") => valeur(cle, reglages[cle]);
  const plan = essayer(() => lireRecette(texte("partition_recipe"), texte("disk_constraints"), texte("wipe_plan")));
  if (!plan) return <Illisible id={id} />;
  const surMesure = valeur("partition_mode", reglages.partition_mode) === "custom";
  const changer = (r: Recette | null) => {
    if (!r) return regler({ partition_mode: "default" });
    // Repasser sur mesure reprend la recette déjà là plutôt que l’exemple proposé.
    if (!surMesure && plan.lu) return regler({ partition_mode: "custom" });
    regler({ partition_mode: "custom", ...ecrireRecette(r) });
  };
  return <EditeurDisques recette={surMesure ? plan.lu : null} changer={changer} reference={reglages.reference} choisirReference={choisirReference} />;
}

function Cartes({ id, reglages, valeur, regler, choisirReference }: PropsPlans & { id: string; choisirReference: (id: string) => void }) {
  const plan = essayer(() => lireReseau(valeur("network_plan", reglages.network_plan)));
  if (!plan) return <Illisible id={id} />;
  return <EditeurReseau cartes={plan.lu.cartes} principale={plan.lu.principale} changer={(cartes, principale) => regler({ network_plan: ecrireReseau(cartes, principale) })} reference={reglages.reference} choisirReference={choisirReference} />;
}

function Brut({ reglages, valeur, regler, refus }: PropsPlans & { refus: Refus }): ReactNode {
  return (
    <div className="flex flex-col gap-5">
      {(Object.keys(PLANS) as Plan[]).map((cle) => {
        const texte = valeur(cle, reglages[cle]);
        const erreur = refus[cle] ?? (essayer(() => lirePlan(texte)) ? undefined : "Ce texte n’est pas un objet JSON valide.");
        return (
          <Carte key={cle} titre={PLANS[cle]}>
            <InputArea aria-label={PLANS[cle]} className="w-full font-mono text-sm" rows={Math.min(14, Math.max(3, texte.split("\n").length))} placeholder="Vide : rien de particulier." value={texte} onChange={(e) => regler({ [cle]: e.target.value })} spellCheck={false} {...enErreur(erreur)} />
          </Carte>
        );
      })}
    </div>
  );
}
