/** « Mon compte » : le mot de passe, les fournisseurs d’identité et les jetons d’accès. */
import { source } from "@donnees";
import { Banner, Button, SensitiveInput } from "@cloudflare/kumo";
import { useEffect, useState, type FormEvent } from "react";
import { useLecture } from "../api/lecture.ts";
import type { MoyensDeConnexion } from "../api/types.ts";
import { Jetons } from "../comptes/jetons.tsx";
import { Carte, EnTete, Page } from "../composants.tsx";
import { useMoi } from "../droits.ts";
import { annoncer } from "../messages.ts";
import { enErreur } from "../modeles/champs.tsx";
import { Echec, useEnvoi } from "../modeles/fenetres.tsx";
import { Attente } from "../reglages/communs.tsx";
import { useRoute } from "../route.ts";

/** Ce que dit le serveur au retour d’une liaison ; les mêmes phrases que sur ses pages. */
const LIAISONS: Record<string, { texte: string; echec: boolean }> = {
  linked: { texte: "Identité liée. Vous pouvez désormais vous connecter avec ce fournisseur.", echec: false },
  "linked-elsewhere": { texte: "Cette identité est déjà liée à un autre compte TWT Deploy.", echec: true },
  "last-break-glass": { texte: "Votre compte est le dernier compte de secours : il doit garder son mot de passe et aucune identité liée. Créez d’abord un autre administrateur avec mot de passe, puis liez votre fournisseur d’identité à un compte personnel.", echec: true },
  "wrong-password": { texte: "Mot de passe incorrect : aucune identité n’a été liée.", echec: true },
};

export function Compte() {
  const moi = useMoi();
  const { segments, parametres } = useRoute();
  const cible = segments[1];
  const code = parametres.get("identity");
  // Le code vient de l’adresse : seuls ceux de la table sont montrés.
  const liaison = code && Object.hasOwn(LIAISONS, code) ? LIAISONS[code] : undefined;
  const { donnees: moyens, erreur } = useLecture(source.connexion);
  const charge = moyens !== undefined;
  // Le défilement agit sur le document après l’affichage ; aucun événement ne correspond à l’arrivée par un lien direct.
  useEffect(() => {
    if (cible === "jetons") document.getElementById("jetons")?.scrollIntoView({ block: "start" });
  }, [cible, charge]);
  return (
    <Page className="max-w-[856px]">
      <EnTete titre="Mon compte" {...(moi ? { texte: `Compte « ${moi.username} », ${moi.admin ? "administrateur de TWT Deploy" : "accès personnalisé"}.` } : {})} />
      <div className="flex flex-col gap-7">
        {liaison && <Banner variant={liaison.echec ? "error" : "default"} title={liaison.texte} />}
        {moyens ? <Connexion moyens={moyens} /> : <Attente erreur={erreur} />}
        {moi && moi.id !== null && (
          <div id="jetons" className="scroll-mt-6">
            <Carte titre="Jetons d’accès (API)" corps="p-0"><Jetons /></Carte>
          </div>
        )}
      </div>
    </Page>
  );
}

const SANS_MOT_DE_PASSE = {
  external: "Votre mot de passe et votre session sont gérés par Authentik.",
  provider: "Votre compte se connecte par un fournisseur d’identité et n’a pas de mot de passe TWT Deploy.",
  reserved: "La connexion par mot de passe est réservée aux comptes de secours. Connectez-vous avec votre fournisseur d’identité.",
};

const texte = "m-0 text-base text-pretty text-kumo-default";

export function Connexion({ moyens }: { moyens: MoyensDeConnexion }) {
  return (
    <>
      <Carte titre="Mot de passe">
        {moyens.password === "available" ? <MotDePasse /> : <p className={texte}>{SANS_MOT_DE_PASSE[moyens.password]}</p>}
      </Carte>
      {moyens.providers && moyens.password !== "external" && <Fournisseurs moyens={moyens} />}
    </>
  );
}

function MotDePasse() {
  const vide = { current: "", password: "", confirm: "" };
  const [v, setV] = useState(vide);
  const { envoi, refus, message, envoyer } = useEnvoi();
  const changer = (e: FormEvent) => {
    e.preventDefault();
    envoyer(async () => {
      const { signed_out } = await source.changerMotDePasse(v.current, v.password, v.confirm);
      setV(vide);
      if (signed_out) return source.deconnecter();
      annoncer("Mot de passe changé", "Vos autres sessions sont fermées.");
    });
  };
  return (
    <form className="flex max-w-md flex-col gap-4" noValidate onSubmit={changer}>
      <SensitiveInput label="Mot de passe actuel" autoComplete="current-password" value={v.current} onValueChange={(current) => setV({ ...v, current })} {...enErreur(refus.current)} />
      <SensitiveInput label="Nouveau mot de passe" autoComplete="new-password" value={v.password} onValueChange={(password) => setV({ ...v, password })} {...(refus.password ? enErreur(refus.password) : { description: "12 caractères au minimum." })} />
      <SensitiveInput label="Le même, encore une fois" autoComplete="new-password" value={v.confirm} onValueChange={(confirm) => setV({ ...v, confirm })} {...enErreur(refus.confirm)} />
      <Echec message={refus.current || refus.password || refus.confirm ? undefined : message} />
      <Button type="submit" variant="secondary" className="self-start" disabled={envoi || !v.current || !v.password || !v.confirm}>Changer le mot de passe</Button>
    </form>
  );
}

function Fournisseurs({ moyens }: { moyens: MoyensDeConnexion }) {
  const [current, setCurrent] = useState("");
  const lies = moyens.methods.filter((m) => m !== "Mot de passe");
  const avecGroupes = moyens.link.filter((f) => f.groups).map((f) => f.label);
  return (
    <Carte titre="Fournisseurs d’identité">
      <div className="flex max-w-md flex-col gap-4">
        <p className={texte}>{lies.length ? `Vous pouvez vous connecter avec : ${lies.join(", ")}.` : "Aucune identité n’est liée à votre compte."}</p>
        {moyens.last_break_glass && (
          <p className={texte}>Votre compte est le dernier compte de secours : il doit garder son mot de passe et aucune identité liée. Créez d’abord un autre administrateur avec mot de passe, puis liez votre fournisseur d’identité à un compte personnel.</p>
        )}
        {moyens.link.length > 0 && (moyens.link_by_password ? (
          // Un vrai formulaire : la liaison quitte la console pour le fournisseur.
          <form method="post" className="flex flex-col gap-4">
            <input type="hidden" name="current" value={current} />
            <input type="hidden" name="retour" value="app" />
            <SensitiveInput label="Mot de passe actuel" autoComplete="current-password" value={current} onValueChange={setCurrent} description="La liaison vous envoie vers le fournisseur, puis vous ramène ici." />
            {moyens.link.map((f) => (
              <Button key={f.name} type="submit" variant="secondary" className="self-start" disabled={!current} formAction={`/admin/profile/oidc/${f.name}`}>Lier mon compte {f.label}</Button>
            ))}
            {avecGroupes.length > 0 && <p className="m-0 text-sm text-pretty text-kumo-subtle">{avecGroupes.join(", ")} transmet vos groupes : une fois votre compte lié, vos droits seront ceux de vos groupes, recalculés à chaque connexion, et remplaceront vos droits actuels. Vous vous connecterez alors par ce fournisseur, plus par mot de passe.</p>}
          </form>
        ) : (
          <p className={texte}>Pour ajouter un fournisseur, connectez-vous avec lui depuis la page de connexion : TWT Deploy vous donnera un code à transmettre à un administrateur, qui le liera à votre compte.</p>
        ))}
      </div>
    </Carte>
  );
}
