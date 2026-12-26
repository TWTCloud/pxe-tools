/** Qui donne les adresses, et sur quelle prise PXE Tools répond. Rien ne s’applique avant la dernière étape. */
import { Banner, Button, Checkbox, Collapsible, Input, Radio, cn } from "@cloudflare/kumo";
import { CaretRightIcon, WarningIcon } from "@phosphor-icons/react";
import { useState, type FormEvent, type ReactNode } from "react";
import { invalider } from "../api/signal.ts";
import { Copiable } from "../composants.tsx";
import { creerGarde } from "../envoi.ts";
import { Actions, Carte, Retour } from "./cadrage.tsx";
import { CHAMPS, cle, demande, erreursDuReseau, limitable, prisesRetenues, saisieInitiale, type Erreurs, type RoleReseau, type Saisie } from "./reseau.ts";
import { garderReseau, Refus, type Configuration } from "./serveur.ts";

interface Echec { titre: string; texte: string }

export function Reseau({ configuration }: { configuration: Configuration }) {
  const { interfaces } = configuration;
  const [garde] = useState(creerGarde);
  const [saisie, setSaisie] = useState<Saisie>(() => saisieInitiale(configuration));
  const [essaye, setEssaye] = useState(false);
  const [refus, setRefus] = useState<Erreurs>({});
  const [echec, setEchec] = useState<Echec>();
  const [envoi, setEnvoi] = useState(false);

  const retenues = prisesRetenues(saisie.prises, interfaces);
  const serveur = saisie.role === "server";
  const variable = serveur && retenues.some((i) => !i.fixed);
  const erreurs: Erreurs = { ...refus, ...(essaye ? erreursDuReseau(saisie, retenues) : {}) };
  const changer = (change: Partial<Saisie>) => {
    setRefus({});
    setEchec(undefined);
    setSaisie({ ...saisie, ...change });
  };
  const enErreur = (champ: keyof Erreurs) => (erreurs[champ] ? { error: erreurs[champ], "aria-invalid": true as const } : {});

  const envoyer = (role?: "console") => {
    const reponse = garde(() => garderReseau(role ? { role } : demande(saisie, retenues)));
    if (!reponse) return;
    setEnvoi(true);
    setEchec(undefined);
    reponse.then(
      ({ next }) => window.location.assign(next),
      (erreur: Error) => {
        setEnvoi(false);
        const champ = erreur instanceof Refus && erreur.champ ? CHAMPS[erreur.champ] : undefined;
        if (champ === "prises") {
          // Le serveur ne reconnaît plus la prise : on montre celles qu’il voit maintenant.
          setEchec({ titre: "Vérifiez la prise réseau", texte: `${erreur.message} Rien n’a été appliqué.` });
          invalider();
        } else if (champ) setRefus({ [champ]: erreur.message });
        else if (erreur instanceof Refus) setEchec({ titre: "Le réseau n’a pas été enregistré", texte: erreur.message });
        else setEchec({ titre: "Le serveur ne répond pas", texte: "Vos réponses sont encore ici. Vérifiez que le serveur est allumé et joignable, puis recommencez." });
      },
    );
  };
  const continuer = (e: FormEvent) => {
    e.preventDefault();
    setEssaye(true);
    if (!variable && Object.keys(erreursDuReseau(saisie, retenues)).length === 0) envoyer();
  };

  const alerte = echec && <Banner role="alert" className="mb-5" variant="error" title={echec.titre} description={echec.texte} />;

  if (interfaces.length === 0)
    return (
      <Carte titre="Ce serveur n’a pas d’adresse réseau" texte="PXE Tools n’a trouvé aucune prise avec une adresse IPv4. Branchez le câble, donnez une adresse à ce serveur, puis relancez la recherche.">
        {alerte}
        <Actions>
          <Button variant="ghost" className="sm:mr-auto sm:-ml-3" loading={envoi} onClick={() => envoyer("console")}>Continuer sans le réseau</Button>
          <Button variant="primary" onClick={invalider}>Rechercher de nouveau</Button>
        </Actions>
      </Carte>
    );

  const adresse = (champ: "premiere" | "derniere" | "passerelle" | "acceptees" | "annonces", label: string, reste: { required?: false; placeholder?: string; description?: string }) => (
    <Input label={label} className="font-mono" value={saisie[champ]} onChange={(e) => changer({ [champ]: e.target.value.trim() })} autoComplete="off" spellCheck={false} {...reste} {...enErreur(champ)} />
  );
  return (
    <Carte titre="Qui donne les adresses sur votre réseau ?" texte="Chez soi et dans la plupart des bureaux, c’est la box ou le routeur. Dans le doute, gardez ce choix.">
      {alerte}
      {variable && <Banner className="mb-5" variant="error" title="Donnez d’abord une adresse fixe à ce serveur" description="Il ne peut pas distribuer les adresses si la sienne peut changer. Réglez-la sur le serveur, ou laissez ce rôle à votre box." />}
      <form noValidate onSubmit={continuer} className="flex flex-col gap-6">
        <Radio.Group aria-label="Qui donne les adresses sur votre réseau ?" appearance="card" value={saisie.role} onValueChange={(role) => changer({ role: role as RoleReseau })}>
          <Radio.Item value="proxy" label="Ma box ou mon routeur (conseillé)" description="Il garde ses réglages. PXE Tools indique seulement aux appareils comment démarrer." />
          <Radio.Item value="external" label="Un serveur DHCP déjà réglé pour le PXE" description="Il annonce lui-même PXE Tools aux appareils. PXE Tools envoie seulement les fichiers." />
          <Radio.Item value="server" label="PXE Tools" description="Seulement s’il n’y a aucun autre serveur DHCP sur ce réseau." />
        </Radio.Group>

        {saisie.role === "external" && retenues.length > 0 && (
          <div className="rounded-lg p-4 ring ring-kumo-hairline">
            <p className="mt-0 mb-2 text-sm text-kumo-subtle">Adresse à annoncer dans votre DHCP</p>
            <ul className="m-0 list-none p-0">{retenues.map((i) => <li key={cle(i)}><Copiable valeur={i.address} /></li>)}</ul>
            <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">Les noms des fichiers de démarrage, selon le type d’appareil, sont dans la documentation.</p>
          </div>
        )}

        {serveur && !variable && (
          <>
            <Banner variant="alert" size="sm" icon={<WarningIcon size={16} weight="fill" />} title="Deux serveurs DHCP sur le même réseau provoquent des coupures. Désactivez d’abord celui de votre routeur." />
            <div className="grid items-start gap-4 sm:grid-cols-2">
              {adresse("premiere", "Première adresse à donner", { placeholder: "192.0.2.100" })}
              {adresse("derniere", "Dernière adresse à donner", { placeholder: "192.0.2.200" })}
              {adresse("passerelle", "Passerelle", { required: false, placeholder: "192.0.2.1" })}
              <Input label="Serveurs DNS" required={false} className="font-mono" placeholder="192.0.2.1" value={saisie.dns} onChange={(e) => changer({ dns: e.target.value })} autoComplete="off" spellCheck={false} description="Trois au plus, séparés par des espaces." {...enErreur("dns")} />
            </div>
            <div>
              <Checkbox label="Je confirme que les autres serveurs DHCP de ce réseau seront désactivés" checked={saisie.accord} onCheckedChange={(accord) => changer({ accord: Boolean(accord) })} />
              {erreurs.accord && <p role="alert" className="mt-1.5 mb-0 text-sm text-kumo-danger">{erreurs.accord}</p>}
            </div>
          </>
        )}

        {interfaces.length > 1 ? (
          <Checkbox.Group legend="Prises réseau du serveur à utiliser" description="Celles qui sont reliées aux appareils à installer." value={saisie.prises} allValues={interfaces.map(cle)} onValueChange={(prises) => changer({ prises })} {...(erreurs.prises ? { error: erreurs.prises } : {})}>
            {interfaces.map((i) => <Checkbox.Item key={cle(i)} value={cle(i)} label={`${i.interface}, adresse ${i.address}`} />)}
          </Checkbox.Group>
        ) : (
          interfaces.map((i) => <p key={cle(i)} className="m-0 text-base text-pretty text-kumo-default">PXE Tools répondra sur la prise <span className="donnee">{i.interface}</span>, adresse <span className="donnee">{i.address}</span>. <span className="text-kumo-subtle">C’est la seule branchée.</span></p>)
        )}

        {limitable(saisie.role, retenues) && (
          <div className="-my-2">
            <Depliable titre="Limiter à une partie du réseau" depart={Boolean(saisie.acceptees || saisie.annonces)} force={Boolean(erreurs.acceptees || erreurs.annonces)}>
              {adresse("acceptees", "Adresses acceptées", { required: false, placeholder: "192.0.2.0/25", description: "Vide : tout le réseau de la prise. L’adresse de ce serveur doit en faire partie." })}
              {saisie.role === "proxy" && adresse("annonces", "Sous-réseau des annonces PXE", { required: false, placeholder: "192.0.2.0/25", description: "À remplir seulement s’il diffère des adresses acceptées." })}
            </Depliable>
          </div>
        )}
        <div className="-mt-6"><Retour vers="/init/usage"><Button type="submit" variant="primary" loading={envoi}>Continuer</Button></Retour></div>
      </form>
    </Carte>
  );
}

/** `force` : une erreur à l’intérieur ne doit pas rester cachée. */
function Depliable({ titre, depart, force, children }: { titre: string; depart: boolean; force: boolean; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(depart);
  const montre = ouvert || force;
  return (
    <Collapsible.Root open={montre} onOpenChange={setOuvert}>
      <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", montre && "rotate-90")} />{titre}</Button>} />
      <Collapsible.Panel><div className="flex flex-col gap-4 pt-3">{children}</div></Collapsible.Panel>
    </Collapsible.Root>
  );
}
