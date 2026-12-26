/** Le premier compte : il a tous les droits, et sa session s’ouvre dès sa création. */
import { Banner, Button, Input } from "@cloudflare/kumo";
import { useState, type FormEvent } from "react";
import { creerGarde } from "../envoi.ts";
import { Actions, Carte, Occupe } from "./cadrage.tsx";
import { ChampSecret } from "./champ-secret.tsx";
import { erreursDuCompte, type Erreurs, type Saisie } from "./compte.ts";
import { creerCompte, Refus } from "./serveur.ts";

type Echec = { genre: "occupe" } | { genre: "message"; titre: string; texte: string };

const CHAMPS: Record<string, keyof Saisie> = { username: "identifiant", password: "motDePasse" };

export function Compte() {
  const [garde] = useState(creerGarde);
  const [saisie, setSaisie] = useState<Saisie>({ identifiant: "", motDePasse: "", encore: "" });
  const [essaye, setEssaye] = useState(false);
  const [refus, setRefus] = useState<Erreurs>({});
  const [echec, setEchec] = useState<Echec>();
  const [envoi, setEnvoi] = useState(false);

  if (echec?.genre === "occupe") return <Occupe reessayer={() => setEchec(undefined)} />;

  const erreurs: Erreurs = { ...refus, ...(essaye ? erreursDuCompte(saisie) : {}) };
  const changer = (change: Partial<Saisie>) => {
    setRefus({});
    setEchec(undefined);
    setSaisie({ ...saisie, ...change });
  };

  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    setEssaye(true);
    if (Object.keys(erreursDuCompte(saisie)).length > 0) return;
    const reponse = garde(() => creerCompte(saisie.identifiant.trim(), saisie.motDePasse));
    if (!reponse) return;
    setEnvoi(true);
    setEchec(undefined);
    reponse.then(
      ({ next }) => window.location.assign(next),
      (erreur: Error) => {
        // Code expiré, ou compte créé dans un autre onglet : le serveur sait quelle page montrer.
        if (erreur instanceof Refus && (erreur.code === "code_required" || erreur.code === "closed")) {
          window.location.assign("/init/admin");
          return;
        }
        setEnvoi(false);
        const champ = erreur instanceof Refus && erreur.champ ? CHAMPS[erreur.champ] : undefined;
        if (champ) setRefus({ [champ]: erreur.message });
        else if (erreur instanceof Refus && erreur.code === "busy") setEchec({ genre: "occupe" });
        else if (erreur instanceof Refus) setEchec({ genre: "message", titre: "Le compte n’a pas été créé", texte: erreur.message });
        // La demande a pu aboutir avant la coupure : la page suivante le dira.
        else setEchec({ genre: "message", titre: "Le serveur ne répond pas", texte: "Votre compte a peut-être été créé. Rechargez cette page quand le serveur répond : elle reprendra au bon endroit." });
      },
    );
  };

  return (
    <Carte titre="Créez votre compte" texte="Il aura tous les droits. Vous pourrez en ajouter d’autres une fois dans la console.">
      {echec && <Banner role="alert" className="mb-5" variant="error" title={echec.titre} description={echec.texte} />}
      <form noValidate onSubmit={envoyer} className="flex flex-col gap-5">
        <Input
          label="Identifiant" placeholder="admin" value={saisie.identifiant} onChange={(e) => changer({ identifiant: e.target.value })}
          autoComplete="username" autoCapitalize="none" spellCheck={false} maxLength={256} autoFocus {...(erreurs.identifiant ? { error: erreurs.identifiant, "aria-invalid": true } : {})}
        />
        <ChampSecret label="Mot de passe" valeur={saisie.motDePasse} changer={(motDePasse) => changer({ motDePasse })} autoComplete="new-password" erreur={erreurs.motDePasse} aide="12 caractères au minimum." />
        <ChampSecret label="Le même, encore une fois" valeur={saisie.encore} changer={(encore) => changer({ encore })} autoComplete="new-password" erreur={erreurs.encore} />
        <div className="-mt-5"><Actions><Button type="submit" variant="primary" loading={envoi}>Créer le compte</Button></Actions></div>
      </form>
    </Carte>
  );
}
