/** Reprendre des modèles déjà rangés dans un dépôt. Le serveur le lit lui-même avant qu’il puisse être retenu. */
import { Banner, Button, Checkbox, Input, Loader, Radio, Select } from "@cloudflare/kumo";
import { CheckCircleIcon } from "@phosphor-icons/react";
import { useState, type FormEvent, type ReactNode } from "react";
import { creerGarde } from "../envoi.ts";
import { Carte, Depliable, Retour } from "./cadrage.tsx";
import { adresseValide, enCours, resultat, suivre, versSsh, type Resultat } from "./git.ts";
import { garderOptions, Refus, verifierDepot, type Configuration, type Sonde } from "./serveur.ts";

const RECAPITULATIF = "/init/done";
const DOCUMENTATION = "https://github.com/TWTCloud/twt-deploy/blob/main/docs/git-private-access.md";

/** Ce qui empêche de continuer, et ce qu’il faut faire. Les autres résultats ont leur propre affichage. */
const ARRETS: Partial<Record<Resultat, { titre: string; texte: string }>> = {
  vide: { titre: "Ce dépôt n’a aucune branche", texte: "Ajoutez-y un premier fichier, puis vérifiez-le de nouveau." },
  invalide: { titre: "Le profil de ce dépôt n’est pas valide", texte: "Corrigez son fichier, ou indiquez un autre emplacement ci-dessous." },
  "sans-git": { titre: "Git n’est pas installé sur le serveur", texte: "Installez-le, puis vérifiez de nouveau. Vous pouvez aussi relier ce dépôt plus tard, depuis les réglages." },
  echec: { titre: "Le dépôt n’a pas pu être lu entièrement", texte: "Vérifiez-le de nouveau dans un instant." },
};

export function Git({ configuration: { options }, sonde: gardee }: { configuration: Configuration; sonde: Sonde | null }) {
  const [garde] = useState(creerGarde);
  const depart = gardee && !enCours(gardee) ? gardee : undefined;
  const [depot, setDepot] = useState(depart?.repository ?? options.git?.repository ?? "");
  const [branche, setBranche] = useState(depart?.inspected_branch ?? depart?.requested_branch ?? options.git?.branch ?? "");
  const [chemin, setChemin] = useState(depart?.requested_profile ?? "");
  const [sonde, setSonde] = useState(depart);
  const [profil, setProfil] = useState("");
  const [entier, setEntier] = useState(false);
  const [envoi, setEnvoi] = useState<"lecture" | "choix">();
  const [refus, setRefus] = useState<Partial<Record<"repository" | "branch" | "profile", string>>>({});
  const [echec, setEchec] = useState<string>();

  const issue = sonde && resultat(sonde);
  const pret = issue === "trouve" || (issue === "plusieurs" && profil !== "") || (issue === "aucun" && entier);
  /** Le dépôt est lu : il manque un choix, pas une nouvelle vérification. */
  const aChoisir = issue === "plusieurs" || (issue === "aucun" && sonde?.whole_allowed);
  const adresseRefusee = depot !== "" && !adresseValide(depot) ? "Une adresse HTTPS ou SSH, sans mot de passe dedans." : refus.repository;

  /** Toute modification rend la lecture précédente caduque. */
  const modifier = (changer: () => void) => {
    changer();
    setSonde(undefined);
    setProfil("");
    setEntier(false);
    setRefus({});
    setEchec(undefined);
  };
  const lancer = (genre: "lecture" | "choix", action: () => Promise<unknown>) => {
    const reponse = garde(action);
    if (!reponse) return;
    setEnvoi(genre);
    setEchec(undefined);
    reponse.then(() => genre === "lecture" && setEnvoi(undefined), (erreur: Error) => {
      setEnvoi(undefined);
      if (erreur instanceof Refus && erreur.code === "unverified") setSonde(undefined);
      if (erreur instanceof Refus && erreur.champ) setRefus({ [erreur.champ]: erreur.message });
      else setEchec(erreur.message);
    });
  };
  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    if (pret && sonde) lancer("choix", () => garderOptions({ git: { probe: sonde.id, profile: profil, whole: issue === "aucun" } }).then(() => window.location.assign(RECAPITULATIF)));
    else if (adresseValide(depot) && !aChoisir) {
      setSonde(undefined);
      lancer("lecture", async () => {
        const lue = await suivre(await verifierDepot({ repository: depot, branch: branche, profile: chemin }));
        setSonde(lue);
        setDepot(lue.repository);
        setBranche(lue.inspected_branch ?? lue.requested_branch);
      });
    }
  };

  const ssh = versSsh(depot);
  const arret = issue && ARRETS[issue];
  const occupe = envoi !== undefined;
  return (
    <Carte titre="Reprendre vos modèles depuis Git" texte="TWT Deploy les importera une fois la configuration appliquée.">
      <form className="flex flex-col gap-5" noValidate onSubmit={envoyer}>
        <Input label="Adresse du dépôt" className="font-mono" placeholder="https://git.example.test/equipe/modeles.git" value={depot} disabled={occupe} onChange={(e) => modifier(() => setDepot(e.target.value.trim()))} spellCheck={false} autoComplete="off" inputMode="url"
          {...(adresseRefusee ? { error: adresseRefusee, "aria-invalid": true } : { description: "HTTPS ou SSH, telle que votre hébergeur Git l’affiche." })} />

        {envoi === "lecture" && <p className="m-0 flex items-center gap-3 text-base text-kumo-default" role="status"><span className="flex" aria-hidden="true"><Loader size={16} /></span>Le serveur lit le dépôt…</p>}
        {echec && <Banner role="alert" variant="error" title="Le dépôt n’a pas été relié" description={echec} />}
        {arret && <Banner role="alert" variant="alert" title={arret.titre} description={arret.texte} />}
        {issue === "trouve" && <p className="m-0 flex items-center gap-2 text-base text-kumo-default" role="status"><CheckCircleIcon size={18} weight="fill" className="shrink-0 text-kumo-success" />Le dépôt répond. Profil trouvé : {sonde?.profiles[0]?.name}.</p>}
        {issue === "plusieurs" && (
          <Radio.Group appearance="card" legend="Ce dépôt contient plusieurs profils. Lequel utiliser ?" value={profil} onValueChange={(v) => setProfil(String(v))}>
            {sonde?.profiles.map(({ name, path }) => <Radio.Item key={path} value={path} label={name} description={path} />)}
          </Radio.Group>
        )}
        {issue === "branche" && <Banner role="alert" variant="alert" title="Choisissez la branche à lire" description="Ce dépôt n’en désigne aucune par défaut. Choisissez-la ci-dessous, puis vérifiez de nouveau." />}
        {issue === "aucun" && (
          <div className="flex flex-col gap-4">
            <Banner variant="alert" title="Aucun profil TWT Deploy dans ce dépôt" description={sonde?.whole_allowed ? "Indiquez son emplacement ci-dessous, ou prenez le dépôt tel quel." : "Indiquez son emplacement ci-dessous, puis vérifiez de nouveau."} />
            {sonde?.whole_allowed && <Checkbox label="Utiliser le dépôt entier" checked={entier} onCheckedChange={(v) => setEntier(Boolean(v))} />}
          </div>
        )}
        {(issue === "inaccessible" || issue === "sans-cle") && (
          <div>
            <Banner role="alert" variant="error" title={issue === "sans-cle" ? "Le serveur n’a pas de clé SSH pour Git" : "Le serveur n’a pas accès à ce dépôt"} description="Vérifiez son adresse. S’il est privé, donnez au serveur une clé de lecture : être connecté à Git dans ce navigateur ne suffit pas." />
            <ol className="mt-4 mb-0 flex list-decimal flex-col gap-2 pl-5 text-base text-pretty text-kumo-default marker:text-kumo-subtle">
              <li>Préparez la clé SSH du serveur : <a href={DOCUMENTATION} target="_blank" rel="noopener noreferrer" className="text-kumo-link">voir la documentation</a>.</li>
              <li>Ajoutez-la aux clés de déploiement du dépôt, en lecture seule.</li>
              <li>{ssh ? "Remplacez l’adresse par celle en SSH." : "Vérifiez de nouveau le dépôt."}</li>
            </ol>
            {ssh && <Button type="button" size="sm" variant="secondary" className="mt-4" onClick={() => modifier(() => setDepot(ssh))}>Utiliser l’adresse SSH</Button>}
          </div>
        )}

        <div className="-my-1">
          <Depliable titre="Branche et emplacement du profil" depart={chemin !== ""} force={Boolean(refus.branch || refus.profile) || issue === "branche" || issue === "invalide" || (issue === "aucun" && !sonde?.whole_allowed)}>
            <Branche branches={sonde?.branches ?? []} valeur={branche} bloque={occupe} erreur={refus.branch} changer={(v) => modifier(() => setBranche(v))} />
            <Input label="Emplacement du profil" required={false} className="font-mono" placeholder="atelier/profil.json" value={chemin} disabled={occupe} onChange={(e) => modifier(() => setChemin(e.target.value.trim()))} spellCheck={false} autoComplete="off"
              {...(refus.profile ? { error: refus.profile, "aria-invalid": true } : { description: "À remplir seulement s’il n’a pas été trouvé." })} />
          </Depliable>
        </div>
        <div className="-mt-5">
          <Retour vers={RECAPITULATIF}>
            <Button type="submit" variant="primary" disabled={!pret && (aChoisir || !adresseValide(depot))} loading={occupe}>{pret || aChoisir ? "Utiliser ce dépôt" : "Vérifier le dépôt"}</Button>
          </Retour>
        </div>
      </form>
    </Carte>
  );
}

/** Une liste une fois le dépôt lu ; avant, on ne connaît pas ses branches. */
function Branche({ branches, valeur, bloque, erreur, changer }: { branches: string[]; valeur: string; bloque: boolean; erreur: string | undefined; changer: (v: string) => void }): ReactNode {
  if (branches.length > 0) return <Select label="Branche" value={valeur || null} placeholder="Choisir une branche" onValueChange={(v) => changer(String(v))} items={Object.fromEntries(branches.map((b) => [b, b]))} />;
  return (
    <Input label="Branche" required={false} className="font-mono" value={valeur} disabled={bloque} onChange={(e) => changer(e.target.value.trim())} spellCheck={false} autoComplete="off"
      {...(erreur ? { error: erreur, "aria-invalid": true } : { description: "Vide : celle que le dépôt désigne par défaut." })} />
  );
}
