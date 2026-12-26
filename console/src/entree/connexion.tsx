/** La connexion : l’annuaire d’abord quand il y en a un, le mot de passe ensuite. */
import { Banner, Button, Collapsible, Input, LinkButton, Loader, cn } from "@cloudflare/kumo";
import { CaretRightIcon } from "@phosphor-icons/react";
import { useState, type FormEvent } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { creerGarde } from "../envoi.ts";
import { Actions, Carte } from "./cadrage.tsx";
import { ChampSecret } from "./champ-secret.tsx";
import { motifDe, versAnnuaire, type Motif } from "./connexion.ts";
import { useDecompte } from "./decompte.ts";
import { lireConnexion, Refus, seConnecter, type OptionsConnexion } from "./serveur.ts";

const parametres = new URLSearchParams(typeof window === "undefined" ? "" : window.location.search);
const SUITE = parametres.get("next");

const MOTIFS: Record<Motif, { title: string; description: string }> = {
  inactivite: { title: "Vous avez été déconnecté", description: "La console était inactive depuis trop longtemps. Vous reviendrez à la page où vous étiez." },
  duree: { title: "Votre session est terminée", description: "Elle dure huit heures au plus. Vous reviendrez à la page où vous étiez." },
  inachevee: { title: "La configuration n’est pas terminée", description: "Connectez-vous avec le compte créé au premier démarrage : elle reprendra où elle s’est arrêtée." },
};

const Indisponible = ({ reessayer }: { reessayer: () => void }) => (
  <Carte titre="La connexion est indisponible" texte="Le serveur est trop occupé pour répondre. Les installations en cours continuent.">
    <Actions><Button variant="primary" onClick={reessayer}>Réessayer</Button></Actions>
  </Carte>
);

export function Connexion() {
  const { donnees: options, erreur } = useLecture(lireConnexion);
  if (options?.mode === "proxy")
    return (
      <Carte titre="Passez par votre portail de connexion" texte="Cette console n’accepte que les personnes déjà identifiées par le portail de votre organisation. Ouvrez-la depuis ce portail, pas depuis l’adresse du serveur.">
        <Actions><Button variant="primary" onClick={() => window.location.reload()}>Réessayer</Button></Actions>
      </Carte>
    );
  if (options?.mode === "unavailable" || (!options && erreur)) return <Indisponible reessayer={invalider} />;
  if (!options) return <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>;
  return <Formulaire options={options} />;
}

type Echec = "identifiants" | "annuaire" | "limite" | "indisponible" | "muet";

const ECHECS: Record<string, Echec> = { invalid_credentials: "identifiants", directory_account: "annuaire", rate_limited: "limite" };

function Formulaire({ options: { providers, break_glass_only: secoursSeul, settings_valid: reglagesValides } }: { options: OptionsConnexion }) {
  const [garde] = useState(creerGarde);
  const [identifiant, setIdentifiant] = useState("");
  const [motDePasse, setMotDePasse] = useState("");
  const [vides, setVides] = useState(false);
  const [echec, setEchec] = useState<Echec>();
  const [envoi, setEnvoi] = useState(false);
  const [reste, setReste] = useDecompte();
  const [secours, setSecours] = useState(providers.length === 0);

  if (echec === "indisponible") return <Indisponible reessayer={() => setEchec(undefined)} />;

  const entrer = (e: FormEvent) => {
    e.preventDefault();
    if (reste > 0) return;
    setVides(true);
    if (!identifiant.trim() || !motDePasse) return;
    const reponse = garde(() => seConnecter(identifiant.trim(), motDePasse, SUITE));
    if (!reponse) return;
    setEnvoi(true);
    setEchec(undefined);
    reponse.then(
      ({ next }) => window.location.assign(next),
      (erreur: Error) => {
        setEnvoi(false);
        if (!(erreur instanceof Refus)) return setEchec("muet");
        setReste(erreur.attente);
        setEchec(ECHECS[erreur.code ?? ""] ?? "indisponible");
      },
    );
  };

  const sousLeMotDePasse = vides && !motDePasse ? "Saisissez votre mot de passe." : echec === "identifiants" ? "Identifiant ou mot de passe incorrect." : reste > 0 ? "Trop d’essais depuis cette adresse. Patientez une minute." : undefined;
  const formulaire = (
    <form className="flex flex-col gap-5" noValidate onSubmit={entrer}>
      <Input
        label="Identifiant" className="w-full" value={identifiant} onChange={(e) => setIdentifiant(e.target.value)}
        autoComplete="username" autoCapitalize="none" spellCheck={false} maxLength={256} autoFocus={providers.length === 0}
        {...(vides && !identifiant.trim() ? { error: "Saisissez votre identifiant.", "aria-invalid": true } : {})}
      />
      <ChampSecret
        label="Mot de passe" valeur={motDePasse} autoComplete="current-password" erreur={sousLeMotDePasse}
        changer={(valeur) => {
          setMotDePasse(valeur);
          if (echec === "identifiants") setEchec(undefined);
        }}
      />
      <Button type="submit" size="lg" variant={providers.length ? "secondary" : "primary"} className="mt-1 w-full justify-center" loading={envoi} disabled={reste > 0}>
        {reste > 0 ? <span className="chiffres">Réessayer dans {reste} s</span> : "Se connecter"}
      </Button>
    </form>
  );

  return (
    <Carte titre="Connectez-vous">
      <Message echec={echec} reglagesValides={reglagesValides} annuaires={providers.map((p) => p.label)} />
      {providers.length > 0 && (
        <div className="flex flex-col gap-2.5">
          {providers.map(({ label, address }, i) => <LinkButton key={address} href={versAnnuaire(address, SUITE)} size="lg" variant={i === 0 ? "primary" : "secondary"} className="w-full justify-center">Se connecter avec {label}</LinkButton>)}
        </div>
      )}
      {secoursSeul ? (
        <Collapsible.Root open={secours} onOpenChange={setSecours} className={cn(providers.length > 0 && "mt-5")}>
          <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", secours && "rotate-90")} />Compte de secours</Button>} />
          <Collapsible.Panel>
            <p className="mt-1 mb-4 text-sm text-pretty text-kumo-subtle">Pour entrer quand l’annuaire est en panne. Les autres comptes n’ouvrent pas la console avec un mot de passe.</p>
            {formulaire}
          </Collapsible.Panel>
        </Collapsible.Root>
      ) : (
        <>
          {providers.length > 0 && <div className="my-6 flex items-center gap-3 text-sm text-kumo-subtle"><span className="h-px flex-1 bg-kumo-line" />ou avec un mot de passe<span className="h-px flex-1 bg-kumo-line" /></div>}
          {formulaire}
        </>
      )}
    </Carte>
  );
}

/** Une seule bannière à la fois : ce qui vient d’échouer, une panne, puis pourquoi on est ici. */
function Message({ echec, reglagesValides, annuaires }: { echec: Echec | undefined; reglagesValides: boolean; annuaires: string[] }) {
  if (echec === "muet") return <Banner role="alert" className="mb-5" variant="error" title="Le serveur ne répond pas" description="Vérifiez que le serveur est allumé et joignable, puis recommencez." />;
  if (echec === "annuaire") return <Banner role="alert" className="mb-5" variant="alert" title="Ce compte passe par l’annuaire" description={`Ses droits viennent de ses groupes. ${annuaires.length === 1 ? `Utilisez « Se connecter avec ${annuaires[0]} ».` : "Connectez-vous avec votre annuaire."}`} />;
  if (!reglagesValides) return <Banner className="mb-5" variant="error" title="La connexion par l’annuaire est en panne" description="Ses réglages sont invalides ; le détail est dans le journal du serveur. Seul un compte de secours peut entrer." />;
  const motif = motifDe(parametres);
  return motif ? <Banner className="mb-5" {...MOTIFS[motif]} /> : null;
}
