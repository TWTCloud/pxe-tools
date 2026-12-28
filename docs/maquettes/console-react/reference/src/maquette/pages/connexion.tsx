/** La connexion, ses échecs, et la demande d’accès d’une identité encore inconnue. */
import { Banner, Button, Collapsible, InlineCopyText, Input, LinkButton, Loader, SensitiveInput, cn } from "@cloudflare/kumo";
import { CaretRightIcon } from "@phosphor-icons/react";
import { useEffect, useState, type FormEvent } from "react";
import { Actions, Cadrage, CarteChoix } from "../cadrage.tsx";
import { SelecteurEtat } from "../etats.tsx";
import { aller, lien, remplacer, useRoute } from "../route.ts";

/** Pourquoi le fournisseur n’a pas ouvert la console, et ce que la personne peut y faire. */
const CAUSES: Record<string, { titre: string; texte: string; recommencer?: boolean }> = {
  injoignable: { titre: "L’annuaire ne répond pas", texte: "Réessayez dans quelques minutes. En attendant, un compte de secours permet d’entrer.", recommencer: true },
  refus: { titre: "L’annuaire a refusé la connexion", texte: "Votre organisation ne vous autorise peut-être pas à ouvrir TWT Deploy. Voyez avec la personne qui gère ces accès.", recommencer: true },
  expiree: { titre: "Cette tentative n’est plus valable", texte: "Elle a expiré, a déjà servi, ou a commencé dans un autre navigateur.", recommencer: true },
  invalide: { titre: "La réponse reçue est inutilisable", texte: "Recommencez. Si cela se répète, un administrateur doit vérifier le réglage de l’annuaire.", recommencer: true },
  groupes: { titre: "Vos groupes sont illisibles", texte: "TWT Deploy en déduit vos droits. Un administrateur doit corriger la liste de groupes envoyée par l’annuaire." },
  desactive: { titre: "Votre compte est désactivé", texte: "Un administrateur de TWT Deploy peut le réactiver, dans Réglages, Comptes et droits." },
  change: { titre: "Votre compte vient de changer", texte: "Il a été modifié pendant la connexion. Recommencez.", recommencer: true },
  occupee: { titre: "La console est occupée", texte: "Elle n’a pas pu terminer la connexion. Réessayez dans un instant.", recommencer: true },
  absent: { titre: "Cet annuaire n’est plus relié", texte: "Il a été retiré des réglages de TWT Deploy. Choisissez un autre moyen de vous connecter." },
};

const ETATS = [
  { titre: "Connexion", etats: [
    { chemin: "/connexion", libelle: "Compte TWT Deploy" },
    { chemin: "/connexion?etat=refuse", libelle: "Identifiants refusés" },
    { chemin: "/connexion?etat=limite", libelle: "Trop d’essais" },
    { chemin: "/connexion?etat=inactivite", libelle: "Déconnexion après inactivité" },
    { chemin: "/connexion?etat=duree", libelle: "Session de 8 heures terminée" },
    { chemin: "/connexion?etat=inachevee", libelle: "Configuration à terminer" },
    { chemin: "/connexion?etat=occupe", libelle: "Connexion indisponible" },
  ] },
  { titre: "Avec un annuaire (OpenID Connect)", etats: [
    { chemin: "/connexion?etat=annuaire", libelle: "Annuaire et mot de passe" },
    { chemin: "/connexion?etat=deux", libelle: "Deux annuaires" },
    { chemin: "/connexion?etat=secours", libelle: "Annuaire seul, compte de secours" },
    { chemin: "/connexion?etat=groupes", libelle: "Compte géré par l’annuaire" },
    { chemin: "/connexion?etat=reglages", libelle: "Réglages de l’annuaire invalides" },
    { chemin: "/connexion?etat=passage", libelle: "Passage par l’annuaire" },
    { chemin: "/connexion?etat=proxy", libelle: "Connexion par un proxy" },
    { chemin: "/connexion/acces", libelle: "Accès à demander" },
  ] },
  { titre: "Connexion impossible", etats: Object.entries(CAUSES).map(([id, c]) => ({ chemin: `/connexion/echec?etat=${id}`, libelle: c.titre })) },
];

export function Connexion() {
  const { segments, parametres } = useRoute();
  const etat = parametres.get("etat");
  const page = segments[1];
  return (
    <Cadrage titre="Console d’administration" sousTitre={<>Serveur <span className="donnee">192.0.2.10</span></>} outils={<SelecteurEtat groupes={ETATS} />}>
      {page === "acces" ? <AccesADemander /> : page === "echec" ? <Echec cause={etat} /> : <Formulaire key={etat} etat={etat} />}
    </Cadrage>
  );
}

const ANNUAIRE = "Exemple SSO";

function Formulaire({ etat }: { etat: string | null }) {
  const [v, setV] = useState({ identifiant: etat === "refuse" || etat === "groupes" ? "technicien" : "", mdp: "" });
  const [refus, setRefus] = useState(etat === "refuse" ? "Identifiant ou mot de passe incorrect." : "");
  const [vides, setVides] = useState(false);
  const [secours, setSecours] = useState(etat === "reglages");
  const [envoi, setEnvoi] = useState(false);
  const [reste, setReste] = useState(etat === "limite" ? 48 : 0);

  // Le décompte suit l’horloge, pas une action : il lui faut une minuterie.
  useEffect(() => {
    if (reste === 0) return;
    const m = window.setTimeout(() => setReste(reste - 1), 1000);
    return () => window.clearTimeout(m);
  }, [reste]);

  if (etat === "passage")
    return (
      <CarteChoix titre="Vous êtes reconnu" texte="La console s’ouvre. Si rien ne se passe, continuez à la main.">
        <div className="flex items-center justify-between gap-3">
          <Loader size={18} aria-label="Ouverture de la console" />
          <LinkButton href={lien("/")} variant="secondary">Continuer</LinkButton>
        </div>
      </CarteChoix>
    );
  if (etat === "proxy")
    return (
      <CarteChoix titre="Passez par votre portail de connexion" texte="Cette console n’accepte que les personnes déjà identifiées par le portail de votre organisation. Ouvrez-la depuis ce portail, pas depuis l’adresse du serveur.">
        <Actions><Button variant="primary" onClick={() => remplacer("/connexion?etat=proxy")}>Réessayer</Button></Actions>
      </CarteChoix>
    );
  if (etat === "occupe")
    return (
      <CarteChoix titre="La connexion est indisponible" texte="Le serveur est trop occupé pour répondre. Les installations en cours continuent.">
        <Actions><Button variant="primary" onClick={() => remplacer("/connexion")}>Réessayer</Button></Actions>
      </CarteChoix>
    );

  const annuaires = etat === "deux" ? [ANNUAIRE, "Prestataires SSO"] : etat === "annuaire" || etat === "secours" || etat === "groupes" ? [ANNUAIRE] : [];
  const secoursSeul = etat === "secours" || etat === "reglages";

  const entrer = (e: FormEvent) => {
    e.preventDefault();
    if (reste > 0) return;
    if (!v.identifiant.trim() || !v.mdp) { setVides(true); return; }
    setRefus("");
    setEnvoi(true);
    window.setTimeout(() => aller(etat === "inachevee" ? "/init/usage?etat=reprise" : "/"), 700);
  };

  const formulaire = (
    <form className="flex flex-col gap-5" noValidate onSubmit={entrer}>
      <Input label="Identifiant" value={v.identifiant} onChange={(e) => setV({ ...v, identifiant: e.target.value })} autoComplete="username" autoCapitalize="none" spellCheck={false} maxLength={256} autoFocus={annuaires.length === 0}
        {...(vides && !v.identifiant.trim() ? { error: "Saisissez votre identifiant." } : {})} />
      <SensitiveInput label="Mot de passe" value={v.mdp} onValueChange={(x) => setV({ ...v, mdp: x })} autoComplete="current-password"
        {...(vides && !v.mdp ? { error: "Saisissez votre mot de passe." } : refus ? { error: refus } : reste > 0 ? { error: "Trop d’essais depuis cette adresse. Patientez une minute." } : {})} />
      <Button type="submit" size="lg" variant={annuaires.length ? "secondary" : "primary"} className="mt-1 w-full justify-center" loading={envoi} disabled={reste > 0}>
        {reste > 0 ? <span className="chiffres">Réessayer dans {reste} s</span> : "Se connecter"}
      </Button>
    </form>
  );

  return (
    <CarteChoix titre="Connectez-vous">
      <Message etat={etat} />
      {annuaires.length > 0 && (
        <div className="flex flex-col gap-2.5">
          {annuaires.map((a, i) => (
            <Button key={a} size="lg" variant={i === 0 ? "primary" : "secondary"} className="w-full justify-center" onClick={() => aller("/connexion?etat=passage")}>Se connecter avec {a}</Button>
          ))}
        </div>
      )}
      {secoursSeul ? (
        <Collapsible.Root open={secours} onOpenChange={setSecours} className={cn(annuaires.length > 0 && "mt-5")}>
          <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", secours && "rotate-90")} />Compte de secours</Button>} />
          <Collapsible.Panel>
            <p className="mt-1 mb-4 text-sm text-pretty text-kumo-subtle">Pour entrer quand l’annuaire est en panne. Les autres comptes n’ouvrent pas la console avec un mot de passe.</p>
            {formulaire}
          </Collapsible.Panel>
        </Collapsible.Root>
      ) : (
        <>
          {annuaires.length > 0 && (
            <div className="my-6 flex items-center gap-3 text-sm text-kumo-subtle"><span className="h-px flex-1 bg-kumo-line" />ou avec un mot de passe<span className="h-px flex-1 bg-kumo-line" /></div>
          )}
          {formulaire}
        </>
      )}
    </CarteChoix>
  );
}

/** Une seule bannière à la fois : celle qui explique pourquoi on est ici. */
function Message({ etat }: { etat: string | null }) {
  switch (etat) {
    case "inactivite":
      return <Banner className="mb-5" title="Vous avez été déconnecté" description="La console était inactive depuis trop longtemps. Vous reviendrez à la page où vous étiez." />;
    case "duree":
      return <Banner className="mb-5" title="Votre session est terminée" description="Elle dure huit heures au plus. Vous reviendrez à la page où vous étiez." />;
    case "inachevee":
      return <Banner className="mb-5" title="La configuration n’est pas terminée" description="Connectez-vous avec le compte créé au premier démarrage : elle reprendra où elle s’est arrêtée." />;
    case "groupes":
      return <Banner className="mb-5" variant="alert" title="Ce compte passe par l’annuaire" description={`Ses droits viennent de ses groupes. Utilisez « Se connecter avec ${ANNUAIRE} ».`} />;
    case "reglages":
      return <Banner className="mb-5" variant="error" title="La connexion par l’annuaire est en panne" description="Ses réglages sont invalides ; le détail est dans le journal du serveur. Seul un compte de secours peut entrer." />;
    default:
      return null;
  }
}

function Echec({ cause }: { cause: string | null }) {
  const c = CAUSES[cause ?? ""] ?? CAUSES.injoignable!;
  return (
    <CarteChoix titre={c.titre} texte={c.texte}>
      <Actions>
        <LinkButton href={lien("/connexion?etat=annuaire")} variant={c.recommencer ? "ghost" : "primary"} className={c.recommencer ? "sm:mr-auto sm:-ml-3" : ""}>Revenir à la connexion</LinkButton>
        {c.recommencer && <Button variant="primary" onClick={() => aller("/connexion?etat=passage")}>Recommencer</Button>}
      </Actions>
    </CarteChoix>
  );
}

function AccesADemander() {
  return (
    <CarteChoix titre="Il vous manque un accès" texte="Vous êtes bien identifié, mais aucun compte TWT Deploy ne vous correspond encore. Donnez ce code à un administrateur.">
      <div className="flex min-h-20 items-center justify-center rounded-xl bg-kumo-canvas px-4 ring ring-kumo-hairline"><InlineCopyText variant="mono" truncate={false} className="gap-3 whitespace-nowrap [&>span:first-child]:text-xl! sm:[&>span:first-child]:text-2xl! [&_svg]:size-4 [&_svg]:opacity-100" labels={{ copyAction: "Copier le code", copied: "Copié" }}>7KQ2-M9XD-4HTR</InlineCopyText></div>
      <p className="mt-4 mb-0 text-base text-pretty text-kumo-default">Dans Réglages, Comptes et droits, il l’associera à votre compte. Vous pourrez alors vous connecter.</p>
      <p className="mt-1.5 mb-0 text-sm text-pretty text-kumo-subtle">Valable 24 heures. À lui seul, ce code n’ouvre rien.</p>
      <Actions><LinkButton href={lien("/connexion?etat=annuaire")} variant="secondary">Revenir à la connexion</LinkButton></Actions>
    </CarteChoix>
  );
}
