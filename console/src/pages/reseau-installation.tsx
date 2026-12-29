/** Le réseau d’un partitionnement manuel, carte par carte. Le moteur juge la saisie et dit ce qui manque. */
import { Input, Select } from "@cloudflare/kumo";
import type { CarteInstallation } from "../api/types.ts";
import { REPARTITIONS } from "../modeles/recette.ts";
import type { ChampsCartes } from "./installation.ts";

const MODES = { dhcp: "Automatique (DHCP)", static: "Adresse fixe", disabled: "Non configurée" };
const ROLES = { "": "Choisir…", master: "Porte l’adresse du groupe", slave: "Réunie au groupe" };

const cleDe = (mac: string) => mac.replaceAll(":", "");
const libelle = (c: CarteInstallation) =>
  [c.name, c.name !== c.mac && c.mac, c.speed_mbps && `${c.speed_mbps} Mbit/s`, c.boot && "démarrage PXE"].filter(Boolean).join(" · ");

type Changement = { parCarte?: boolean; cartes?: ChampsCartes };

export function ReseauDeLInstallation({ cartes, dns, parCarte, champs, changer }: {
  cartes: CarteInstallation[]; dns: string[]; parCarte: boolean; champs: ChampsCartes; changer: (c: Changement) => void;
}) {
  const demarrage = cartes.find((c) => c.boot);
  return (
    <>
      <Select label="Réseau de cette installation" className="w-full" value={parCarte ? "cartes" : "modele"} onValueChange={(v) => changer({ parCarte: v === "cartes" })}
        items={{ modele: "Celui du modèle, ou DHCP sans modèle", ...(demarrage ? { cartes: "Régler carte par carte" } : {}) }}
        description={demarrage ? "Pour plusieurs cartes, un VLAN ou des cartes réunies."
          : "La carte de démarrage PXE ne figure pas dans le dernier inventaire : relancez la découverte pour régler le réseau carte par carte."} />
      {parCarte && demarrage && (
        <>
          <Select label="Carte principale du serveur installé" className="w-full" value={champs.network_primary ?? cleDe(demarrage.mac)}
            onValueChange={(v) => changer({ cartes: { ...champs, network_primary: String(v) } })}
            items={Object.fromEntries(cartes.map((c) => [cleDe(c.mac), libelle(c)]))}
            description="Elle porte la route par défaut. L’installation passe toujours par la carte de démarrage PXE : laissez celle-ci en DHCP si la principale ne joint pas TWT Deploy." />
          {cartes.map((c) => <ReglagesDUneCarte key={c.mac} carte={c} dns={dns} champs={champs} changer={changer} />)}
        </>
      )}
    </>
  );
}

function ReglagesDUneCarte({ carte, dns, champs, changer }: { carte: CarteInstallation; dns: string[]; champs: ChampsCartes; changer: (c: Changement) => void }) {
  const cle = cleDe(carte.mac);
  const champ = (nom: string): `net_${string}` => `net_${cle}_${nom}`;
  const valeur = (nom: string, defaut = "") => champs[champ(nom)] ?? defaut;
  const ecrire = (saisie: Record<string, string>) => {
    const suite: ChampsCartes = { ...champs };
    for (const [nom, v] of Object.entries(saisie)) suite[champ(nom)] = v;
    changer({ cartes: suite });
  };
  // Comme le moteur : la carte de démarrage est en DHCP, les autres ne sont pas configurées.
  const mode = valeur("mode", carte.boot ? "dhcp" : "disabled");
  // Une adresse fixe part avec les valeurs montrées.
  const choisirMode = (v: string) => ecrire(v === "static" ? { mode: v, cidr: valeur("cidr", "24"), dns: valeur("dns", dns.join(" ")) } : { mode: v });
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
      <legend className="mb-4 p-0 text-base font-medium text-kumo-default">{libelle(carte)}</legend>
      <Select label="Adresse IPv4" className="w-full" value={mode} onValueChange={(v) => choisirMode(String(v))} items={MODES} />
      {mode === "static" && (
        <div className="grid gap-4 sm:grid-cols-2">
          <Input label="Adresse" className="font-mono" placeholder="192.0.2.40" value={valeur("ip")} onChange={(e) => ecrire({ ip: e.target.value.trim() })} autoComplete="off" />
          <Input label="Préfixe" className="font-mono" inputMode="numeric" value={valeur("cidr", "24")} onChange={(e) => ecrire({ cidr: e.target.value.trim() })} autoComplete="off" />
          <Input label="Passerelle (carte principale)" required={false} className="font-mono" placeholder="192.0.2.1" value={valeur("gateway")} onChange={(e) => ecrire({ gateway: e.target.value.trim() })} autoComplete="off" />
          <Input label="Serveurs DNS" className="font-mono" value={valeur("dns", dns.join(" "))} onChange={(e) => ecrire({ dns: e.target.value })} autoComplete="off" />
        </div>
      )}
      <div className="grid gap-4 sm:grid-cols-2">
        <Input label="VLAN" required={false} inputMode="numeric" value={valeur("vlan")} onChange={(e) => ecrire({ vlan: e.target.value.trim() })} autoComplete="off" description="Numéro de 1 à 4094." />
        <Input label="Groupe de cartes réunies" required={false} className="font-mono" placeholder="bond0" maxLength={15} value={valeur("bond")} autoComplete="off" spellCheck={false} description="Le même nom sur deux cartes ou plus."
          onChange={(e) => ecrire(e.target.value.trim() ? { bond: e.target.value.trim() } : { bond: "", role: "" })} />
        {valeur("bond") && <Select label="Rôle dans le groupe" className="w-full" value={valeur("role")} onValueChange={(v) => ecrire({ role: String(v) })} items={ROLES} />}
        {valeur("role") === "master" && (
          <Select label="Partage entre les cartes" className="w-full" value={valeur("bond_mode", "active-backup")} onValueChange={(v) => ecrire({ bond_mode: String(v) })} items={REPARTITIONS} />
        )}
      </div>
    </fieldset>
  );
}
