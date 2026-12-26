/** La première étape : le code affiché par le serveur prouve que la personne y a accès. */
import { Banner, Button, ClipboardText, Input } from "@cloudflare/kumo";
import { useEffect, useState, type FormEvent } from "react";
import { useLecture } from "../api/lecture.ts";
import { creerGarde } from "../envoi.ts";
import { Actions, Carte } from "./cadrage.tsx";
import { mettreEnForme } from "./lien.ts";
import { donnerCode, lireAcces, Refus } from "./serveur.ts";

/** Retient, pour cet onglet, que le code a déjà été accepté : revenir ici veut alors dire qu’il a expiré. */
const DEJA_DONNE = "pxe-code-accepte";

const dejaDonne = () => {
  try {
    return sessionStorage.getItem(DEJA_DONNE) !== null;
  } catch {
    return false;
  }
};

const retenir = () => {
  try {
    sessionStorage.setItem(DEJA_DONNE, "1");
  } catch {
    /* L’étape s’ouvrira sans dire pourquoi le code est redemandé. */
  }
};

type Echec = { genre: "vide" | "refuse" | "pause" | "occupe" | "muet" } | { genre: "autre"; texte: string };

const SOUS_LE_CHAMP: Partial<Record<Echec["genre"], string>> = {
  vide: "Saisissez le code affiché par le serveur.",
  refuse: "Ce n’est pas le code actuel. Il change à chaque redémarrage de PXE Tools : relisez-le sur le serveur.",
  pause: "Cinq codes refusés de suite. Profitez de la pause pour relire le code sur le serveur.",
};

export function Code({ duLien }: { duLien: string | undefined }) {
  const acces = useLecture(lireAcces).donnees;
  const [garde] = useState(creerGarde);
  const [redemande] = useState(dejaDonne);
  const [code, setCode] = useState(duLien ?? "");
  const [echec, setEchec] = useState<Echec>();
  const [reste, setReste] = useState(0);
  const [envoi, setEnvoi] = useState(false);

  // Le décompte suit l’horloge, pas une action : il lui faut une minuterie.
  useEffect(() => {
    if (reste === 0) return;
    const minuterie = setTimeout(() => {
      setReste(reste - 1);
      if (reste === 1) setEchec(undefined);
    }, 1000);
    return () => clearTimeout(minuterie);
  }, [reste]);

  if (echec?.genre === "occupe")
    return (
      <Carte titre="Le serveur est occupé" texte="Une configuration ou une mise à jour est déjà en cours, peut-être dans un autre onglet. Attendez qu’elle se termine.">
        <Actions><Button variant="primary" onClick={() => setEchec(undefined)}>Réessayer</Button></Actions>
      </Carte>
    );

  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    if (reste > 0) return;
    if (!code.trim()) {
      setEchec({ genre: "vide" });
      return;
    }
    const reponse = garde(() => donnerCode(code));
    if (!reponse) return;
    setEnvoi(true);
    setEchec(undefined);
    reponse.then(
      ({ next }) => {
        retenir();
        window.location.assign(next);
      },
      (erreur: Error) => {
        // La configuration s’est terminée ailleurs : le serveur sait quelle page montrer.
        if (erreur instanceof Refus && erreur.code === "closed") {
          window.location.assign("/init");
          return;
        }
        setEnvoi(false);
        if (!(erreur instanceof Refus)) setEchec({ genre: "muet" });
        else if (erreur.code === "invalid_code") setEchec({ genre: "refuse" });
        else if (erreur.code === "busy") setEchec({ genre: "occupe" });
        else if (erreur.attente > 0) {
          setEchec({ genre: "pause" });
          setReste(erreur.attente);
        } else setEchec({ genre: "autre", texte: erreur.message });
      },
    );
  };

  const sousLeChamp = echec && SOUS_LE_CHAMP[echec.genre];
  return (
    <Carte
      titre={duLien ? "Votre code est déjà rempli" : "Entrez le code de configuration"}
      texte={duLien ? "Il vient du lien d’installation. Il prouve que ce serveur est bien le vôtre." : "Il prouve que ce serveur est bien le vôtre. Vous le trouvez à la fin de l’installation, dans le terminal."}
    >
      {echec?.genre === "muet" && <Banner role="alert" className="mb-5" variant="error" title="Le serveur ne répond pas" description="Votre code est encore ici. Vérifiez que le serveur est allumé et joignable, puis recommencez." />}
      {echec?.genre === "autre" && <Banner role="alert" className="mb-5" variant="error" title="Le code n’a pas pu être vérifié" description={echec.texte} />}
      {redemande && acces?.granted === false && !duLien && !echec && <Banner className="mb-5" title="Redonnez le code pour continuer" description="Par sécurité, il est redemandé au bout de 15 minutes et après un redémarrage de PXE Tools." />}
      <form noValidate onSubmit={envoyer}>
        <Input
          label="Code de configuration" size="lg" className="w-full font-mono text-lg tracking-[0.08em]" placeholder="0123-4567" value={code}
          onChange={(e) => {
            setEchec(undefined);
            setCode(mettreEnForme(e.target.value));
          }}
          autoComplete="off" autoCapitalize="off" spellCheck={false} inputMode="numeric" autoFocus disabled={reste > 0}
          {...(sousLeChamp ? { error: sousLeChamp, "aria-invalid": true } : duLien ? {} : { description: "Le tiret est facultatif." })}
        />
        {(!duLien || echec) && (
          <div className="mt-6 border-t border-kumo-hairline pt-5">
            <p className="mt-0 mb-2.5 text-base text-kumo-default">{acces?.container ? "Pour l’afficher de nouveau, lancez dans le conteneur :" : "Pour l’afficher de nouveau, lancez sur le serveur :"}</p>
            <ClipboardText text={acces?.container ? "cat /run/pxe-tools-guided/setup-code" : "sudo pxe-tools setup"} labels={{ copyAction: "Copier la commande" }} tooltip={{ text: "Copier", copiedText: "Copié" }} className="w-full" />
          </div>
        )}
        <Actions>
          <Button type="submit" variant="primary" loading={envoi} disabled={reste > 0}>{reste > 0 ? <span className="chiffres">Réessayer dans {reste} s</span> : "Continuer"}</Button>
        </Actions>
      </form>
    </Carte>
  );
}
