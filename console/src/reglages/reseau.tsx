/** Le démarrage par le réseau : qui donne les adresses, et sur quelles interfaces. */
import { source } from "@donnees";
import { Banner, Button, Checkbox, Input, Radio } from "@cloudflare/kumo";
import { WarningIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { ReseauPxe, RoleReseau, SaisieReseau } from "../api/types.ts";
import { Confirmation } from "../composants.tsx";
import { annoncer } from "../messages.ts";
import { enErreur, type Refus } from "../modeles/champs.tsx";
import { Attente, Depliable, Section } from "./communs.tsx";

const ROLES: { value: RoleReseau; label: string; description: string }[] = [
  { value: "proxy", label: "Ma box ou mon routeur (conseillé)", description: "Il garde ses réglages. TWT Deploy indique seulement aux appareils comment démarrer." },
  { value: "external", label: "Un serveur DHCP déjà réglé pour le PXE", description: "Il annonce lui-même TWT Deploy aux appareils. TWT Deploy envoie seulement les fichiers." },
  { value: "server", label: "TWT Deploy", description: "Seulement s’il n’y a aucun autre serveur DHCP sur ce réseau." },
  { value: "console", label: "Personne : démarrage par le réseau désactivé", description: "Pour découvrir la console sans toucher au réseau." },
];

export interface FormulaireReseau {
  role: RoleReseau;
  addresses: string[];
  custom: string;
  proxy: string;
  first: string;
  last: string;
  gateway: string;
  dns: string;
  confirm: boolean;
}

export const formulaireDe = (r: ReseauPxe): FormulaireReseau => ({
  role: r.role,
  addresses: r.addresses.filter((a) => a.selected).map((a) => a.value),
  custom: r.custom_subnet ?? "",
  proxy: r.proxy_subnet ?? "",
  first: r.dhcp?.first ?? "",
  last: r.dhcp?.last ?? "",
  gateway: r.dhcp?.gateway ?? "",
  dns: r.dhcp?.dns.join(" ") ?? "",
  // La confirmation se redonne à chaque changement.
  confirm: false,
});

/** Une portée personnalisée ne vaut que pour une seule interface, hors serveur DHCP. */
export const porteeReglable = (f: FormulaireReseau) => f.role !== "server" && f.addresses.length === 1;

export const saisieReseau = (f: FormulaireReseau): SaisieReseau => ({
  role: f.role,
  addresses: f.role === "console" ? [] : f.addresses,
  custom_subnet: f.role !== "console" && porteeReglable(f) && f.custom.trim() ? f.custom.trim() : null,
  proxy_subnet: f.role === "proxy" && f.proxy.trim() ? f.proxy.trim() : null,
  dhcp: f.role === "server"
    ? { first: f.first.trim(), last: f.last.trim(), gateway: f.gateway.trim(), dns: f.dns.split(/[\s,]+/).filter(Boolean), confirm: f.confirm }
    : null,
});

/** Tant que le réseau s’applique, l’état est redemandé : la console redémarre entre-temps. */
export const rythme = (enAttente: boolean) => (enAttente ? 3000 : undefined);

export function DemarrageReseau() {
  const [suivi, setSuivi] = useState(false);
  const { donnees, erreur } = useLecture(source.reseau, rythme(suivi));
  // Ajusté pendant le rendu : la cadence découle de la dernière réponse.
  if (donnees && donnees.pending !== suivi) setSuivi(donnees.pending);
  return (
    <Section id="demarrage-reseau">
      {donnees ? <Formulaire key={JSON.stringify(formulaireDe(donnees))} reseau={donnees} /> : <Attente erreur={erreur} />}
    </Section>
  );
}

export function Formulaire({ reseau }: { reseau: ReseauPxe }) {
  const [f, setF] = useState(() => formulaireDe(reseau));
  const [confirmer, setConfirmer] = useState(false);
  const [refus, setRefus] = useState<Refus>({});
  const changer = (c: Partial<FormulaireReseau>) => setF((x) => ({ ...x, ...c }));
  const change = JSON.stringify(saisieReseau(f)) !== JSON.stringify(saisieReseau(formulaireDe(reseau)));
  const complet = (f.role === "console" || f.addresses.length > 0) && (f.role !== "server" || (f.confirm && f.first !== "" && f.last !== ""));

  const appliquer = async () => {
    setRefus({});
    try {
      await source.reglerReseau(saisieReseau(f));
    } catch (erreur) {
      if (erreur instanceof ErreurApi && erreur.champ) setRefus({ [erreur.champ]: erreur.message });
      throw erreur;
    }
    annoncer("Réglage enregistré", "La console redémarre pour l’appliquer.", "info");
    invalider();
  };

  return (
    <div className="flex flex-col gap-5">
      {reseau.pending && <Banner size="sm" title="La console applique le réseau et redémarre. Cette page reprend toute seule." />}
      <Radio.Group legend="Qui donne les adresses sur votre réseau ?" appearance="card" value={f.role} onValueChange={(r) => changer({ role: r as RoleReseau, confirm: false })}>
        {ROLES.map((r) => <Radio.Item key={r.value} value={r.value} label={r.label} description={r.description} />)}
      </Radio.Group>
      {refus.role && <p role="alert" className="m-0 text-base text-kumo-danger">{refus.role}</p>}
      {f.role !== "console" && (
        <>
          <Checkbox.Group legend="Prises réseau du serveur à utiliser" description="Celles qui sont reliées aux appareils à installer." value={f.addresses} allValues={reseau.addresses.map((a) => a.value)} onValueChange={(x) => changer({ addresses: x, confirm: false })} {...(refus.addresses ? { error: refus.addresses } : {})}>
            {reseau.addresses.map((a) => <Checkbox.Item key={a.value} value={a.value} label={`${a.interface}, adresse ${a.address}, réseau ${a.subnet}`} />)}
          </Checkbox.Group>
          {reseau.addresses.length === 0 && <p className="m-0 text-base text-kumo-subtle">Aucune interface avec une adresse IPv4 détectée. Vérifiez qu’elle est branchée.</p>}
          {reseau.missing_interfaces && <p className="m-0 text-sm text-pretty text-kumo-subtle">Des interfaces enregistrées sont indisponibles. Réactivez-les avant d’enregistrer pour les conserver.</p>}
        </>
      )}
      {f.role === "server" && (
        <>
          <Banner variant="alert" size="sm" icon={<WarningIcon size={16} weight="fill" />} title="Deux serveurs DHCP sur le même réseau provoquent des coupures. Désactivez d’abord celui de votre routeur." />
          <div className="grid gap-4 sm:grid-cols-2">
            <Input label="Première adresse à donner" className="font-mono" value={f.first} onChange={(e) => changer({ first: e.target.value })} {...enErreur(refus["dhcp.first"])} />
            <Input label="Dernière adresse à donner" className="font-mono" value={f.last} onChange={(e) => changer({ last: e.target.value })} {...enErreur(refus["dhcp.last"])} />
            <Input label="Passerelle (facultatif)" className="font-mono" value={f.gateway} onChange={(e) => changer({ gateway: e.target.value })} {...enErreur(refus["dhcp.gateway"])} />
            <Input label="Serveurs DNS (facultatif)" className="font-mono" value={f.dns} onChange={(e) => changer({ dns: e.target.value })} {...(refus["dhcp.dns"] ? enErreur(refus["dhcp.dns"]) : { description: "Trois au plus, séparés par des espaces." })} />
          </div>
          <Checkbox label="Je confirme que les autres serveurs DHCP de ce réseau seront désactivés" checked={f.confirm} onCheckedChange={(x) => changer({ confirm: Boolean(x) })} />
          {refus["dhcp.confirm"] && <p role="alert" className="m-0 text-base text-kumo-danger">{refus["dhcp.confirm"]}</p>}
        </>
      )}
      {f.role !== "console" && (porteeReglable(f) || f.role === "proxy") && (
        <Depliable titre="Limiter à une partie du réseau" ouvertAuDepart={f.custom !== "" || f.proxy !== ""}>
          {porteeReglable(f) && <Input label="Adresses acceptées (facultatif)" placeholder="192.0.2.0/25" className="font-mono" value={f.custom} onChange={(e) => changer({ custom: e.target.value })} {...(refus.custom_subnet ? enErreur(refus.custom_subnet) : { description: "Vide : tout le réseau de la prise." })} />}
          {f.role === "proxy" && <Input label="Sous-réseau des annonces PXE (facultatif)" placeholder="192.0.2.0/25" className="font-mono" value={f.proxy} onChange={(e) => changer({ proxy: e.target.value })} {...(refus.proxy_subnet ? enErreur(refus.proxy_subnet) : { description: "À remplir seulement s’il diffère des adresses acceptées." })} />}
        </Depliable>
      )}
      <div className="flex justify-end">
        <Button variant="primary" disabled={!change || !complet || reseau.pending} onClick={() => setConfirmer(true)}>Enregistrer et appliquer</Button>
      </div>
      <Confirmation ouvert={confirmer} fermer={() => setConfirmer(false)} titre="Changer le démarrage par le réseau ?" action="Changer" surAction={appliquer}
        texte={`${f.role === "console" ? "Les appareils ne pourront plus démarrer par le réseau. " : f.role === "server" ? "TWT Deploy va distribuer les adresses du réseau. " : ""}La console redémarre pour appliquer ce réglage : elle est coupée environ une minute.`} />
    </div>
  );
}
