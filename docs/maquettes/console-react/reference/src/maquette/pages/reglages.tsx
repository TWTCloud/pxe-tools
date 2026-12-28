import { Badge, Banner, Button, Checkbox, DropdownMenu, Input, InputArea, LayerDialog, LinkButton, Radio, Select, SensitiveInput, Switch, TableOfContents, cn } from "@cloudflare/kumo";
import { CheckCircleIcon, DotsThreeIcon, KeyIcon, PlusIcon, ProhibitIcon, WarningIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Carte, Confirmation, Copiable, Depliable, Details, MotACopier } from "../composants.tsx";
import { annoncer, changerParc, lireEtat, modifier, useMaquette } from "../magasin.ts";
import { aller, lien, remplacer, useRoute } from "../route.ts";
import { SECTIONS } from "./sections.ts";

export function Reglages() {
  const { segments } = useRoute();
  const demandee = segments[1];
  const [active, setActive] = useState(demandee ?? SECTIONS[0]?.id ?? "");
  const manuel = useRef(0);

  const viser = (id: string, doux = true) => {
    manuel.current = Date.now();
    setActive(id);
    document.getElementById(`s-${id}`)?.scrollIntoView({ behavior: doux ? "smooth" : "auto", block: "start" });
  };

  useEffect(() => {
    if (demandee && SECTIONS.some((s) => s.id === demandee)) window.setTimeout(() => viser(demandee, false), 30);
  }, [demandee]);

  useEffect(() => {
    const zone = document.getElementById("contenu");
    if (!zone) return;
    const suivre = () => {
      if (Date.now() - manuel.current < 700) return;
      const fin = zone.scrollTop + zone.clientHeight >= zone.scrollHeight - 8;
      const haut = zone.getBoundingClientRect().top + 140;
      const passees = SECTIONS.filter((s) => (document.getElementById(`s-${s.id}`)?.getBoundingClientRect().top ?? Infinity) <= haut);
      setActive((fin ? SECTIONS.at(-1) : (passees.at(-1) ?? SECTIONS[0]))?.id ?? "");
    };
    zone.addEventListener("scroll", suivre, { passive: true });
    return () => zone.removeEventListener("scroll", suivre);
  }, []);

  return (
    <>
      <header className="border-b border-kumo-hairline px-4 pt-6 pb-6 md:px-8 md:pt-8">
        <h1 className="m-0 font-heading text-[28px] leading-9 font-semibold tracking-[-0.02em]">Réglages</h1>
        <p className="mt-1.5 mb-0 text-base text-pretty text-kumo-subtle">Tout fonctionne avec les réglages d’origine. Changez seulement ce dont vous avez besoin.</p>
      </header>
      <div className="border-b border-kumo-hairline px-4 py-3 md:px-8 xl:hidden">
        <Select aria-label="Aller à une section" className="w-full sm:w-72" value={active} onValueChange={(v) => { remplacer(`/reglages/${v}`); viser(String(v)); }} items={Object.fromEntries(SECTIONS.map((s) => [s.id, s.titre]))} />
      </div>
      <div className="mx-auto grid w-full max-w-[1160px] items-start gap-x-14 px-4 py-6 md:px-8 md:py-8 xl:grid-cols-[minmax(0,792px)_220px]">
        <div className="flex min-w-0 flex-col gap-7">
          <DemarrageReseau />
          <MisesAJour />
          <Comptes />
          <Acces />
          <Decouverte />
          <MenuDemarrage />
          <Ansible />
          <Danger />
        </div>
        <nav aria-label="Sommaire des réglages" className="sticky top-8 max-xl:hidden">
          <TableOfContents>
            <TableOfContents.List>
              {(["Essentiel", "Avancé"] as const).map((groupe) => (
                <TableOfContents.Group key={groupe} label={groupe}>
                  {SECTIONS.filter((s) => s.groupe === groupe).map((s) => (
                    <TableOfContents.Item
                      key={s.id} active={active === s.id} href={`#/reglages/${s.id}`}
                      onClick={(e: React.MouseEvent) => { e.preventDefault(); remplacer(`/reglages/${s.id}`); viser(s.id); }}
                    >
                      {s.titre}
                    </TableOfContents.Item>
                  ))}
                </TableOfContents.Group>
              ))}
            </TableOfContents.List>
          </TableOfContents>
        </nav>
      </div>
    </>
  );
}

function Section({ id, commande, children, corps }: { id: string; commande?: ReactNode; children: ReactNode; corps?: string }) {
  return (
    <section id={`s-${id}`} className="scroll-mt-6">
      <Carte titre={SECTIONS.find((s) => s.id === id)?.titre} commande={commande} {...(corps ? { corps } : {})}>{children}</Carte>
    </section>
  );
}

const Enregistrer = ({ change, surClic }: { change: boolean; surClic: () => void }) => (
  <Button size="sm" variant={change ? "primary" : "secondary"} disabled={!change} onClick={surClic}>Enregistrer</Button>
);

/** Une ligne de réglage : intitulé et explication à gauche, commande à droite. */
function Ligne({ titre, texte, children }: { titre: ReactNode; texte?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3 border-t border-kumo-hairline px-4 py-3.5 first:border-t-0">
      <div className="min-w-0 flex-1 basis-72">
        <div className="text-base font-medium text-kumo-default">{titre}</div>
        {texte && <div className="mt-0.5 text-sm text-pretty text-kumo-subtle">{texte}</div>}
      </div>
      {children}
    </div>
  );
}

/* ----------------------------------------------------------- Démarrage par le réseau */

const CIDR = /^(\d{1,3}\.){3}\d{1,3}\/\d{1,2}$/;

function DemarrageReseau() {
  const depart = { role: "proxy", interfaces: ["eth0"], acceptes: "192.0.2.0/24", annonces: "", debut: "192.0.2.100", fin: "192.0.2.200", passerelle: "192.0.2.1", dns: "192.0.2.1" };
  const [garde, setGarde] = useState(depart);
  const [v, setV] = useState(depart);
  const [confirmer, setConfirmer] = useState(false);
  const [accord, setAccord] = useState(false);
  const change = JSON.stringify(v) !== JSON.stringify(garde);
  const erreur = CIDR.test(v.acceptes) ? undefined : "Exemple : 192.0.2.0/24";
  const erreurAnnonces = v.role !== "proxy" || !v.annonces || CIDR.test(v.annonces) ? undefined : "Exemple : 192.0.2.0/24, ou rien.";
  const erreurDns = v.dns.split(" ").filter(Boolean).length > 3 ? "Trois serveurs au plus." : undefined;
  const complet = v.role !== "serveur" || (accord && !erreurDns);
  const appliquer = () => { setGarde(v); setAccord(false); annoncer("Réglage enregistré", "La console redémarre pour l’appliquer. Rechargez la page dans une minute.", "info"); };
  return (
    <Section id="demarrage-reseau" commande={<Enregistrer change={change && !erreur && !erreurAnnonces && complet && v.interfaces.length > 0} surClic={() => setConfirmer(true)} />}>
      <div className="flex flex-col gap-5">
        <Radio.Group legend="Qui donne les adresses sur votre réseau ?" appearance="card" value={v.role} onValueChange={(r) => setV({ ...v, role: String(r) })}>
          <Radio.Item value="proxy" label="Ma box ou mon routeur (conseillé)" description="Il garde ses réglages. TWT Deploy indique seulement aux appareils comment démarrer." />
          <Radio.Item value="externe" label="Un serveur DHCP déjà réglé pour le PXE" description="Il annonce lui-même TWT Deploy aux appareils. TWT Deploy envoie seulement les fichiers." />
          <Radio.Item value="serveur" label="TWT Deploy" description="Seulement s’il n’y a aucun autre serveur DHCP sur ce réseau." />
          <Radio.Item value="desactive" label="Personne : démarrage par le réseau désactivé" description="Pour découvrir la console sans toucher au réseau." />
        </Radio.Group>
        {v.role === "serveur" && (
          <>
            <Banner variant="alert" size="sm" icon={<WarningIcon size={16} weight="fill" />} title="Deux serveurs DHCP sur le même réseau provoquent des coupures. Désactivez d’abord celui de votre routeur." />
            <div className="grid gap-4 sm:grid-cols-2">
              <Input label="Première adresse à donner" className="font-mono" value={v.debut} onChange={(e) => setV({ ...v, debut: e.target.value })} />
              <Input label="Dernière adresse à donner" className="font-mono" value={v.fin} onChange={(e) => setV({ ...v, fin: e.target.value })} />
              <Input label="Passerelle" required={false} className="font-mono" value={v.passerelle} onChange={(e) => setV({ ...v, passerelle: e.target.value.trim() })} />
              <Input label="Serveurs DNS" required={false} className="font-mono" value={v.dns} onChange={(e) => setV({ ...v, dns: e.target.value })} {...(erreurDns ? { error: erreurDns, "aria-invalid": true } : { description: "Trois au plus, séparés par des espaces." })} />
            </div>
            <Checkbox label="Je confirme que les autres serveurs DHCP de ce réseau seront désactivés" checked={accord} onCheckedChange={(x) => setAccord(Boolean(x))} />
          </>
        )}
        {v.role === "externe" && (
          <div className="rounded-lg p-4 ring ring-kumo-hairline">
            <Details lignes={[{ libelle: "Adresse à annoncer dans votre DHCP", valeur: <Copiable valeur="192.0.2.10" /> }]} />
            <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">Les noms des fichiers de démarrage, selon le type d’appareil, sont dans la documentation.</p>
          </div>
        )}
        <Checkbox.Group legend="Prises réseau du serveur à utiliser" description="Celles qui sont reliées aux appareils à installer." value={v.interfaces} allValues={["eth0", "eth1"]} onValueChange={(x) => setV({ ...v, interfaces: x })} {...(v.interfaces.length ? {} : { error: "Choisissez au moins une prise." })}>
          <Checkbox.Item value="eth0" label="eth0, adresse 192.0.2.10" />
          <Checkbox.Item value="eth1" label="eth1, non branchée" disabled />
        </Checkbox.Group>
        <Depliable titre="Limiter à une partie du réseau">
          <Input label="Adresses acceptées" className="font-mono" value={v.acceptes} onChange={(e) => setV({ ...v, acceptes: e.target.value.trim() })} description="Les appareils en dehors de cette plage sont ignorés." {...(erreur ? { error: erreur, "aria-invalid": true } : {})} />
          {v.role === "proxy" && <Input label="Sous-réseau des annonces PXE" required={false} className="font-mono" value={v.annonces} onChange={(e) => setV({ ...v, annonces: e.target.value.trim() })} {...(erreurAnnonces ? { error: erreurAnnonces, "aria-invalid": true } : { description: "À remplir seulement s’il diffère des adresses acceptées." })} />}
        </Depliable>
      </div>
      <Confirmation ouvert={confirmer} fermer={() => setConfirmer(false)} titre="Changer le démarrage par le réseau ?" action="Changer"
        texte={`${v.role === "desactive" ? "Les appareils ne pourront plus démarrer par le réseau. " : v.role === "serveur" ? "TWT Deploy va distribuer les adresses du réseau. " : ""}La console redémarre pour appliquer ce réglage : elle est coupée environ une minute.`} surAction={appliquer} />
    </Section>
  );
}

/* --------------------------------------------------------------------- Mises à jour */

function MisesAJour() {
  const { traitementArrete } = useMaquette();
  const [canal, setCanal] = useState("stable");
  const services = [
    { nom: "Console web", ok: true }, { nom: "Envoi des fichiers de démarrage", ok: true }, { nom: "Traitement des tâches", ok: !traitementArrete },
  ];
  return (
    <Section id="mises-a-jour" corps="p-0">
      <Ligne titre="TWT Deploy 0.1.0 bêta 49" texte="À jour. Dernière recherche hier à 04:00.">
        <Button size="sm" variant="secondary" onClick={() => annoncer("TWT Deploy est à jour")}>Rechercher</Button>
      </Ligne>
      <Ligne titre="Versions proposées" texte={canal === "stable" ? "Seulement les versions éprouvées." : "Les nouveautés en avance, avec plus de risques de panne."}>
        <Select aria-label="Versions proposées" size="sm" value={canal} onValueChange={(v) => { setCanal(String(v)); annoncer("Réglage enregistré"); }} items={{ stable: "Stables", test: "De test" }} />
      </Ligne>
      <Ligne titre="Logiciels du serveur" texte="3 mises à jour de sécurité disponibles. Elles s’installent avec le gestionnaire de paquets du serveur." />
      <Ligne titre="État des services" texte={
        <>
          <ul className="m-0 mt-1.5 grid list-none gap-x-6 gap-y-1.5 p-0 sm:grid-cols-2">
            {services.map((s) => (
              <li key={s.nom} className="flex items-center gap-2"><span className={cn("size-2 shrink-0 rounded-full", s.ok ? "bg-kumo-success" : "bg-kumo-danger")} /><span className={cn(!s.ok && "font-medium text-kumo-danger")}>{s.nom}{s.ok ? "" : " : ne répond pas"}</span></li>
            ))}
          </ul>
          {traitementArrete && <p className="mt-2 mb-0">Sur le serveur, relancez le service <span className="donnee">pxe-tools-worker</span>.</p>}
        </>
      } />
    </Section>
  );
}

/* ------------------------------------------------------------------ Comptes et droits */

interface Compte { nom: string; admin: boolean; droits: string[]; vous?: boolean; actif?: boolean }
const DROITS = ["Consulter les appareils", "Programmer les installations", "Redémarrer et arrêter les appareils", "Effacer des disques", "Supprimer des appareils", "Gérer les systèmes et les modèles", "Modifier les réglages"];

function Comptes() {
  const [comptes, setComptes] = useState<Compte[]>([{ nom: "admin", admin: true, droits: [], vous: true }, { nom: "technicien", admin: false, droits: DROITS.slice(0, 3) }]);
  const [edition, setEdition] = useState<Compte | "nouveau" | null>(null);
  const [retrait, setRetrait] = useState<Compte | null>(null);
  const [journal, setJournal] = useState(false);
  const activer = (nom: string, actif: boolean) => setComptes((l) => l.map((x) => (x.nom === nom ? { ...x, actif } : x)));
  return (
    <Section id="comptes" corps="p-0" commande={<Button size="sm" variant="secondary" icon={PlusIcon} onClick={() => setEdition("nouveau")}>Ajouter un compte</Button>}>
      {comptes.map((c) => (
        <Ligne key={c.nom} titre={<span className="flex items-center gap-2">{c.nom}{c.vous && <Badge variant="outline">Vous</Badge>}{c.actif === false && <Badge variant="outline">Désactivé</Badge>}</span>} texte={c.admin ? "Administrateur : tous les droits" : c.droits.length ? c.droits.join(", ") : "Aucun droit"}>
          <DropdownMenu>
            <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${c.nom}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
            <DropdownMenu.Content className="min-w-52">
              <DropdownMenu.Item icon={KeyIcon} onClick={() => (c.vous ? aller("/compte") : setEdition(c))}>{c.vous ? "Gérer mon compte" : "Modifier les droits…"}</DropdownMenu.Item>
              {!c.vous && <><DropdownMenu.Separator />{c.actif === false
                ? <DropdownMenu.Item icon={CheckCircleIcon} onClick={() => { activer(c.nom, true); annoncer("Compte réactivé", c.nom); }}>Réactiver</DropdownMenu.Item>
                : <DropdownMenu.Item icon={ProhibitIcon} variant="danger" onClick={() => setRetrait(c)}>Désactiver…</DropdownMenu.Item>}</>}
            </DropdownMenu.Content>
          </DropdownMenu>
        </Ligne>
      ))}
      <Ligne titre="Connexion d’entreprise" texte="Aucun annuaire relié. La liaison (OpenID Connect) se prépare sur le serveur, dans le fichier de configuration." />
      <Ligne titre="Journal des accès" texte="Les changements de comptes, de droits et de jetons."><Button size="sm" variant="secondary" onClick={() => setJournal(true)}>Consulter</Button></Ligne>
      <FenetreCompte edition={edition} fermer={() => setEdition(null)} noms={comptes.map((c) => c.nom)} valider={(c) => {
        setComptes((l) => (edition === "nouveau" ? [...l, c] : l.map((x) => (x.nom === c.nom ? { ...x, ...c } : x))));
        annoncer(edition === "nouveau" ? "Compte ajouté" : "Droits enregistrés", c.nom);
      }} />
      <Confirmation ouvert={retrait !== null} fermer={() => setRetrait(null)} danger titre={`Désactiver le compte « ${retrait?.nom ?? ""} » ?`} texte="Cette personne ne pourra plus se connecter. Ses actions passées restent dans l’activité, et vous pourrez réactiver le compte." action="Désactiver" surAction={() => { if (retrait) activer(retrait.nom, false); annoncer("Compte désactivé", retrait?.nom); }} />
      <LayerDialog.Root open={journal} onOpenChange={setJournal}>
        <LayerDialog.Content closeLabel="Fermer">
          <LayerDialog.Title>Journal des accès</LayerDialog.Title>
          <LayerDialog.Body>
            <ul className="m-0 list-none p-0 text-base">
              {[["admin", "Jeton créé : Suivi du parc", "hier à 15:42"], ["admin", "Droits modifiés : technicien", "20 décembre"], ["admin", "Compte créé : technicien", "2 décembre"]].map(([qui, quoi, quand], i) => (
                <li key={i} className="flex flex-wrap justify-between gap-x-4 border-t border-kumo-hairline py-2.5 first:border-t-0"><span><span className="font-medium">{qui}</span> <span className="text-kumo-subtle">{quoi}</span></span><span className="text-sm text-kumo-subtle">{quand}</span></li>
              ))}
            </ul>
          </LayerDialog.Body>
        </LayerDialog.Content>
      </LayerDialog.Root>
    </Section>
  );
}

function FenetreCompte({ edition, fermer, noms, valider }: { edition: Compte | "nouveau" | null; fermer: () => void; noms: string[]; valider: (c: Compte) => void }) {
  const [garde, setGarde] = useState(edition);
  const [nom, setNom] = useState("");
  const [mdp, setMdp] = useState("");
  const [role, setRole] = useState("limite");
  const [droits, setDroits] = useState<string[]>([]);
  const [essaye, setEssaye] = useState(false);
  useEffect(() => {
    if (!edition) return;
    setGarde(edition); setEssaye(false); setMdp("");
    const c = edition === "nouveau" ? null : edition;
    setNom(c?.nom ?? ""); setRole(c?.admin ? "admin" : "limite"); setDroits(c?.droits ?? DROITS.slice(0, 1));
  }, [edition]);
  const nouveau = garde === "nouveau";
  const erreurNom = !nouveau ? undefined : !/^[a-z0-9._-]{2,64}$/i.test(nom) ? "Deux caractères au minimum, sans espace ni accent." : noms.includes(nom) ? "Ce nom est déjà pris." : undefined;
  const erreurMdp = nouveau && mdp.length < 12 ? "12 caractères au minimum." : undefined;
  return (
    <LayerDialog.Root open={edition !== null} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>{nouveau ? "Ajouter un compte" : `Droits de « ${nom} »`}</LayerDialog.Title>
        <LayerDialog.Body>
          <div className="flex flex-col gap-5">
            {nouveau && (
              <>
                <Input label="Nom de connexion" value={nom} onChange={(e) => setNom(e.target.value.trim())} autoCapitalize="none" spellCheck={false} {...(essaye && erreurNom ? { error: erreurNom, "aria-invalid": true } : {})} />
                <SensitiveInput label="Mot de passe" value={mdp} onValueChange={setMdp} autoComplete="new-password" {...(essaye && erreurMdp ? { error: erreurMdp } : { description: "12 caractères au minimum." })} />
              </>
            )}
            <Radio.Group legend="Droits" value={role} onValueChange={(v) => setRole(String(v))}>
              <Radio.Item value="limite" label="Choisir ce que cette personne peut faire" />
              <Radio.Item value="admin" label="Administrateur : tous les droits" />
            </Radio.Group>
            {role === "limite" && (
              <div className="flex flex-col gap-2.5 rounded-lg p-4 ring ring-kumo-hairline">
                {DROITS.map((d) => <Checkbox key={d} label={d} checked={droits.includes(d)} onCheckedChange={(v) => setDroits((l) => (v ? [...l, d] : l.filter((x) => x !== d)))} />)}
              </div>
            )}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action onClick={() => { setEssaye(true); if (erreurNom || erreurMdp) return; valider({ nom, admin: role === "admin", droits: DROITS.filter((d) => droits.includes(d)) }); fermer(); }}>{nouveau ? "Ajouter" : "Enregistrer"}</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}

/* ------------------------------------------------------------------ Accès à la console */

function Acces() {
  const [delai, setDelai] = useState("480");
  const [delaiGarde, setDelaiGarde] = useState("480");
  const [port, setPort] = useState("443");
  const portGarde = "443";
  const { montrer } = useMaquette();
  const derriereProxy = montrer.includes("console-proxy");
  const [occupe, setOccupe] = useState(false);
  const [essai, setEssai] = useState<string | null>(null);
  const [certificat, setCertificat] = useState("Créé par TWT Deploy. Le navigateur affiche un avertissement la première fois.");
  const [fenetre, setFenetre] = useState(false);
  const [source, setSource] = useState("letsencrypt");
  const [domaine, setDomaine] = useState("");
  const [annuaire, setAnnuaire] = useState("");
  const [racine, setRacine] = useState("");
  const [contact, setContact] = useState("");
  const [conditions, setConditions] = useState(false);
  const [chaine, setChaine] = useState("");
  const [cle, setCle] = useState("");
  // Le port 80 sert au démarrage des appareils : le moteur le refuse.
  const portOk = /^\d+$/.test(port) && Number(port) > 0 && Number(port) < 65536 && Number(port) !== 80;
  const delaiOk = /^\d+$/.test(delai) && Number(delai) >= 1 && Number(delai) <= 480;
  const pret = source === "fichier" ? Boolean(chaine && cle) : domaine.includes(".") && conditions && (source !== "prive" || (annuaire.startsWith("https://") && Boolean(racine)));
  return (
    <Section id="acces" corps="p-0">
      <Ligne titre="Déconnexion automatique" texte={delaiOk ? "Minutes sans activité. Une session dure au plus 8 heures. Pris en compte à la prochaine connexion." : "Un nombre de minutes, de 1 à 480."}>
        <span className="flex items-center gap-2">
          <Input aria-label="Déconnexion automatique, en minutes" size="sm" className="w-20 font-mono" value={delai} onChange={(e) => setDelai(e.target.value.trim())} inputMode="numeric" {...(delaiOk ? {} : { "aria-invalid": true })} />
          <Button size="sm" variant="secondary" disabled={!delaiOk || delai === delaiGarde} onClick={() => { setDelaiGarde(delai); annoncer("Réglage enregistré"); }}>Enregistrer</Button>
        </span>
      </Ligne>
      <Ligne titre="Certificat de sécurité" texte={certificat}>
        <Button size="sm" variant="secondary" onClick={() => { setConditions(false); setCle(""); setFenetre(true); }}>Remplacer…</Button>
      </Ligne>
      <Ligne titre="Port de la console" texte={derriereProxy ? "Vous passez par un proxy. Pour changer le port, ouvrez la console directement à l’adresse du serveur."
        : essai ? <>Le port {essai} est ouvert à l’essai pendant deux minutes. Ouvrez-le et confirmez là-bas ; sinon, la console garde le port {portGarde}.</>
        : occupe ? <span className="text-kumo-danger">Le port {port} ne peut pas être ouvert : un autre programme l’utilise peut-être. La console reste sur le port {portGarde}.</span>
        : !portOk ? (port === "80" ? "Le port 80 sert déjà au démarrage des appareils." : "Un nombre entre 1 et 65535.")
        : port !== portGarde ? `Autorisez d’abord le port ${port} dans votre pare-feu. Rien ne change tant que vous n’avez pas confirmé.`
        : "443 est le port habituel. En changer modifie l’adresse de la console."}>
        {derriereProxy ? null : essai ? (
          <span className="flex flex-wrap items-center gap-2">
            <LinkButton size="sm" variant="primary" href={lien("/nouveau-port")}>Ouvrir le port {essai}</LinkButton>
            <Button size="sm" variant="secondary" onClick={() => { setPort(portGarde); setEssai(null); }}>Annuler l’essai</Button>
          </span>
        ) : (
          <span className="flex items-center gap-2">
            <Input aria-label="Port de la console" size="sm" className="w-20 font-mono" value={port} onChange={(e) => { setPort(e.target.value.trim()); setOccupe(false); }} inputMode="numeric" {...(portOk && !occupe ? {} : { "aria-invalid": true })} />
            <Button size="sm" variant="secondary" disabled={!portOk || port === portGarde} onClick={() => (montrer.includes("port-occupe") ? setOccupe(true) : setEssai(port))}>Essayer</Button>
          </span>
        )}
      </Ligne>
      <LayerDialog.Root open={fenetre} onOpenChange={setFenetre}>
        <LayerDialog.Content closeLabel="Fermer">
          <LayerDialog.Title>Remplacer le certificat</LayerDialog.Title>
          <LayerDialog.Description>Avec un certificat reconnu, le navigateur n’affiche plus d’avertissement.</LayerDialog.Description>
          <LayerDialog.Body>
            <div className="flex flex-col gap-5">
              <Radio.Group legend="D’où vient le certificat ?" value={source} onValueChange={(v) => setSource(String(v))}>
                <Radio.Item value="letsencrypt" label="Let’s Encrypt, avec renouvellement automatique" />
                <Radio.Item value="prive" label="L’autorité de mon entreprise (ACME)" />
                <Radio.Item value="fichier" label="J’ai déjà un certificat" />
              </Radio.Group>
              {source === "fichier" ? (
                <>
                  <InputArea label="Certificat et chaîne (PEM)" placeholder="-----BEGIN CERTIFICATE-----" className="font-mono" rows={4} value={chaine} onChange={(e) => setChaine(e.target.value)} spellCheck={false} />
                  <InputArea label="Clé privée (PEM)" placeholder="-----BEGIN PRIVATE KEY-----" className="font-mono" rows={4} value={cle} onChange={(e) => setCle(e.target.value)} spellCheck={false} autoComplete="off" />
                </>
              ) : (
                <>
                  <Input label="Nom de la console" placeholder="pxe.exemple.test" value={domaine} onChange={(e) => setDomaine(e.target.value.trim())} spellCheck={false} description="L’autorité doit trouver ce nom et joindre le port 80 du serveur." />
                  {source === "prive" && (
                    <>
                      <Input label="Adresse de l’autorité (répertoire ACME)" placeholder="https://ca.exemple.test/acme/directory" value={annuaire} onChange={(e) => setAnnuaire(e.target.value.trim())} spellCheck={false} />
                      <InputArea label="Certificat racine (PEM)" placeholder="-----BEGIN CERTIFICATE-----" className="font-mono" rows={4} value={racine} onChange={(e) => setRacine(e.target.value)} spellCheck={false} />
                    </>
                  )}
                  <Input label="Adresse de contact" type="email" required={false} placeholder="admin@exemple.test" value={contact} onChange={(e) => setContact(e.target.value.trim())} />
                  <Checkbox label="J’accepte les conditions de l’autorité choisie" checked={conditions} onCheckedChange={(v) => setConditions(Boolean(v))} />
                </>
              )}
            </div>
          </LayerDialog.Body>
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action disabled={!pret} onClick={() => { setFenetre(false); setCertificat(source === "fichier" ? "Importé. Pensez à le renouveler avant son expiration." : `Demandé pour ${domaine}, puis renouvelé automatiquement.`); annoncer(source === "fichier" ? "Certificat remplacé" : "Certificat demandé", "Rechargez la page pour l’utiliser."); }}>Remplacer</LayerDialog.Action>
          </LayerDialog.Actions>
        </LayerDialog.Content>
      </LayerDialog.Root>
    </Section>
  );
}

/* ------------------------------------------------------------- Découverte, menu, Ansible */

function Decouverte() {
  const depart = { methode: "http", attente: "60", dns: "192.0.2.1" };
  const [garde, setGarde] = useState(depart);
  const [v, setV] = useState(depart);
  return (
    <Section id="decouverte" commande={<Enregistrer change={JSON.stringify(v) !== JSON.stringify(garde)} surClic={() => { setGarde(v); annoncer("Réglage enregistré"); }} />}>
      <div className="flex flex-col gap-5">
        <Select label="Après l’inventaire, éteindre un appareil inutilisé" className="w-full" value={v.attente} onValueChange={(x) => setV({ ...v, attente: String(x) })} items={{ "60": "Au bout d’une heure", "720": "Au bout de 12 heures", "1440": "Au bout de 24 heures" }} description="L’appareil attend vos instructions pendant ce temps." />
        <Input label="DNS proposé pour les adresses fixes" className="font-mono" value={v.dns} onChange={(e) => setV({ ...v, dns: e.target.value })} description="Il préremplit le champ DNS quand vous donnez une adresse fixe à une installation." />
        <Depliable titre="Méthode d’envoi des fichiers">
          <Radio.Group legend="Méthode" value={v.methode} onValueChange={(x) => setV({ ...v, methode: String(x) })}>
            <Radio.Item value="http" label="HTTP, rapide (conseillé)" />
            <Radio.Item value="tftp" label="TFTP, pour des appareils anciens" />
          </Radio.Group>
        </Depliable>
      </div>
    </Section>
  );
}

function MenuDemarrage() {
  const [ipxe, setIpxe] = useState(false);
  const [cle, setCle] = useState(false);
  return (
    <Section id="menu-demarrage" corps="p-0">
      <Ligne titre="Proposer iPXE dans le menu" texte="Pour les personnes qui utilisent déjà leurs propres scripts de démarrage.">
        <Switch size="sm" aria-label="Proposer iPXE dans le menu" checked={ipxe} onCheckedChange={(x) => { setIpxe(x); annoncer("Réglage enregistré"); }} />
      </Ligne>
      <Ligne titre="Clé Secure Boot" texte="Secure Boot vérifie que le système démarré est de confiance. Cette clé prouve que TWT Deploy l’est.">
        <Button size="sm" variant="secondary-destructive" onClick={() => setCle(true)}>Renouveler…</Button>
      </Ligne>
      <Confirmation ouvert={cle} fermer={() => setCle(false)} danger titre="Renouveler la clé Secure Boot ?" texte="Les appareils qui utilisent la clé actuelle devront accepter la nouvelle, une fois, devant leur écran. À faire seulement si la clé a pu être copiée." action="Renouveler la clé" surAction={() => annoncer("Clé renouvelée", "Elle servira au prochain démarrage par le réseau.")} />
    </Section>
  );
}

function Ansible() {
  const [actif, setActif] = useState(false);
  return (
    <Section id="ansible" commande={<Switch size="sm" aria-label="Activer Ansible" checked={actif} onCheckedChange={(v) => { setActif(v); annoncer(v ? "Ansible activé" : "Ansible désactivé"); }} />}>
      <p className="m-0 text-base text-pretty text-kumo-default">Configure les appareils automatiquement après leur installation, avec vos propres recettes. Module facultatif, utile si vous connaissez déjà Ansible.</p>
      {actif && (
        <div className="mt-5 flex flex-col gap-4 border-t border-kumo-hairline pt-5">
          <Input label="Dépôt Git des recettes" placeholder="https://git.exemple.test/recettes.git" spellCheck={false} description="Le même dépôt peut aussi fournir les modèles d’installation." />
          <SensitiveInput label="Mot de passe du coffre (Vault)" description="Seulement si vos recettes sont chiffrées." />
        </div>
      )}
    </Section>
  );
}

/* --------------------------------------------------------------------- Zone de danger */

function Danger() {
  const [fenetre, setFenetre] = useState<"inventaire" | "tout" | null>(null);
  const [saisie, setSaisie] = useState("");
  const ouvrir = (f: "inventaire" | "tout") => { setSaisie(""); setFenetre(f); };
  const total = lireEtat().appareils.length;
  return (
    <Section id="danger" corps="p-0">
      <Ligne titre="Effacer l’inventaire" texte="Oublie tous les appareils et leur historique. Vos comptes, réglages et modèles sont conservés."><Button size="sm" variant="secondary-destructive" onClick={() => ouvrir("inventaire")}>Effacer l’inventaire…</Button></Ligne>
      <Ligne titre="Réinitialiser TWT Deploy" texte="Efface tout : appareils, systèmes, modèles, comptes, réglages et clé Secure Boot."><Button size="sm" variant="secondary-destructive" onClick={() => ouvrir("tout")}>Réinitialiser…</Button></Ligne>
      <Confirmation ouvert={fenetre !== null} fermer={() => setFenetre(null)} danger bloque={saisie !== "REINITIALISER"} titre={fenetre === "tout" ? "Réinitialiser TWT Deploy ?" : "Effacer l’inventaire ?"} action={fenetre === "tout" ? "Tout réinitialiser" : "Effacer l’inventaire"}
        texte={fenetre === "tout" ? <>Tout sera perdu, y compris votre compte, et le démarrage par le réseau sera coupé. Pour recommencer, il faudra le code que <span className="donnee">sudo pxe-tools setup</span> affiche sur le serveur.</> : `${total} appareils et leur historique seront oubliés. Ils réapparaîtront un par un s’ils démarrent à nouveau par le réseau.`}
        surAction={() => { changerParc("vide"); if (fenetre === "tout") aller("/init/reinitialisation"); else { aller("/"); annoncer("Inventaire effacé"); } }}>
        <Input label={<>Saisissez <MotACopier mot="REINITIALISER" /> pour confirmer</>} value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
      </Confirmation>
    </Section>
  );
}
