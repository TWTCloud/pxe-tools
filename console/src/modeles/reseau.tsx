/** Les cartes réseau d’un modèle Debian, réglées une par une. Repris de la maquette. */
import { Banner, Button, Checkbox, Collapsible, Input, LayerDialog, Select, cn } from "@cloudflare/kumo";
import { CaretRightIcon, PlusIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Carte } from "../composants.tsx";
import { ChoixReference, Problemes, type Reference } from "./disques.tsx";
import { ADRESSE_FIXE_EN_ATTENTE, REPARTITIONS, adresseFixeEnAttente, carteReseau, refusAdresse, refusCartes, type CarteReseau } from "./recette.ts";

type Adresse = Pick<CarteReseau, "ip" | "prefixe" | "passerelle" | "dns">;
const MODES = { dhcp: "Automatique (DHCP)", static: "Adresse fixe", disabled: "Désactivée" };

function ChampsAdresse({ v, changer, montrer }: { v: Adresse; changer: (c: Partial<Adresse>) => void; montrer: boolean }) {
  const refus = refusAdresse(v);
  const suite = (cle: keyof Adresse, aide: string) => ((montrer || v[cle]) && refus[cle] ? { error: refus[cle], "aria-invalid": true } : { description: aide });
  return (
    <div className="grid gap-4 sm:grid-cols-2">
      <Input label="Adresse" className="font-mono" placeholder="192.0.2.40" value={v.ip} onChange={(e) => changer({ ip: e.target.value.trim() })} {...suite("ip", "Libre sur votre réseau.")} />
      <Input label="Préfixe" className="font-mono" inputMode="numeric" value={v.prefixe} onChange={(e) => changer({ prefixe: e.target.value.trim() })} {...suite("prefixe", "24 équivaut au masque 255.255.255.0.")} />
      <Input label="Passerelle" className="font-mono" placeholder="192.0.2.1" value={v.passerelle} onChange={(e) => changer({ passerelle: e.target.value.trim() })} {...suite("passerelle", "Le plus souvent, votre routeur.")} />
      <Input label="Serveurs DNS" className="font-mono" placeholder="192.0.2.1" value={v.dns} onChange={(e) => changer({ dns: e.target.value })} {...suite("dns", "Séparés par des espaces.")} />
    </div>
  );
}

export function EditeurReseau({ cartes, principale, modeSansPlan, changer, reference, choisirReference }: {
  cartes: CarteReseau[];
  principale: number;
  /** Le mode du champ « à plat », seul appliqué quand aucune carte n’est réglée. */
  modeSansPlan: string;
  changer: (cartes: CarteReseau[], principale: number) => void;
  reference: Reference | null;
  choisirReference: (id: string) => void;
}) {
  const [ouverte, setOuverte] = useState<number | null>(null);
  const refus = refusCartes(cartes, principale);
  const connues = reference?.selected ? reference.interfaces : [];
  const enregistrer = (c: CarteReseau, demarrage: boolean) => {
    const rang = ouverte === null || ouverte < 0 ? cartes.length : ouverte;
    changer(cartes.length === rang ? [...cartes, c] : cartes.map((x, i) => (i === rang ? c : x)), demarrage ? rang : principale);
    setOuverte(null);
  };
  const retirer = () => {
    const rang = ouverte ?? 0;
    changer(cartes.filter((_, i) => i !== rang), rang === principale ? 0 : rang < principale ? principale - 1 : principale);
    setOuverte(null);
  };
  return (
    <div className="flex flex-col gap-5">
      {reference && <ChoixReference reference={reference} changer={choisirReference} quoi="ses cartes réseau" />}
      {adresseFixeEnAttente(cartes, principale, modeSansPlan) && <Banner variant="alert" title="L’adresse fixe de la carte de démarrage n’est pas encore appliquée" description="Elle est enregistrée dans le modèle, mais le système installé demandera une adresse automatique (DHCP) au premier démarrage." />}
      <Problemes titre="À corriger avant d’enregistrer" liste={refus} />
      <Carte titre="Cartes réseau, réglées une par une" corps="p-0">
        <ul className="m-0 list-none p-0">
          {cartes.map((c, i) => (
            <li key={i} className="border-t border-kumo-hairline first:border-t-0">
              <button type="button" onClick={() => setOuverte(i)} className="flex min-h-14 w-full cursor-pointer items-center gap-3 px-4 py-2.5 text-left hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
                <span className="min-w-0 flex-1">
                  <span className="block text-base font-medium">{i === principale ? "Carte de démarrage" : `Carte ${i + 1}`}{c.mac && <span className="donnee ml-2 font-normal text-kumo-subtle">{c.mac}</span>}</span>
                  <span className="block text-sm text-pretty text-kumo-subtle">{resumeCarte(c)}{i === principale && adresseFixeEnAttente(cartes, principale, modeSansPlan) && `, ${ADRESSE_FIXE_EN_ATTENTE}`}</span>
                </span>
                <CaretRightIcon size={12} className="shrink-0 text-kumo-subtle" />
              </button>
            </li>
          ))}
          {cartes.length === 0 && <li className="px-4 py-4 text-base text-kumo-subtle">Aucune carte réglée : les champs ci-dessus s’appliquent à la carte de démarrage.</li>}
        </ul>
        <div className="border-t border-kumo-hairline px-4 py-2"><Button size="sm" variant="ghost" icon={PlusIcon} className="-ml-2.5" onClick={() => setOuverte(-1)}>Ajouter une carte</Button></div>
      </Carte>
      <LayerDialog.Root open={ouverte !== null} onOpenChange={(o) => !o && setOuverte(null)}>
        {ouverte !== null && <FenetreCarte c={cartes[ouverte]} principale={ouverte === principale || cartes.length === 0} reference={connues} groupes={[...new Set(cartes.map((c) => c.groupe).filter(Boolean))]} valider={enregistrer} retirer={retirer} />}
      </LayerDialog.Root>
    </div>
  );
}

function resumeCarte(c: CarteReseau): string {
  if (c.groupe && !c.porteuse) return `Réunie dans « ${c.groupe} »`;
  const adresse = c.mode === "static" ? `Adresse fixe ${c.ip || "à compléter"}/${c.prefixe}` : MODES[c.mode];
  return [adresse, c.vlan && `réseau virtuel ${c.vlan}`, c.groupe && `porte l’adresse de « ${c.groupe} »`].filter(Boolean).join(", ");
}

function FenetreCarte({ c, principale: depart, reference, groupes, valider, retirer }: { c: CarteReseau | undefined; principale: boolean; reference: Reference["interfaces"]; groupes: string[]; valider: (c: CarteReseau, principale: boolean) => void; retirer: () => void }) {
  const [v, setV] = useState(c ?? carteReseau());
  const [principale, setPrincipale] = useState(depart);
  const [avance, setAvance] = useState(Boolean(c?.vlan || c?.groupe));
  const [essaye, setEssaye] = useState(false);
  const changer = (x: Partial<CarteReseau>) => setV((y) => ({ ...y, ...x }));
  const proposees = reference.map((n): [string, string] => [n.mac, `${n.name}, ${n.mac}`]);
  if (v.mac && proposees.length > 0 && !proposees.some(([m]) => m === v.mac)) proposees.push([v.mac, `${v.mac}, absente de cet appareil`]);
  const macRequise = !principale && v.mode !== "disabled";
  const erreurMac = v.mac ? (/^([0-9a-f]{2}:){5}[0-9a-f]{2}$/.test(v.mac) ? undefined : "Exemple : 02:00:00:00:00:01") : (macRequise || v.groupe) && essaye ? "Nécessaire pour reconnaître cette carte." : undefined;
  const membreSimple = Boolean(v.groupe) && !v.porteuse;
  const erreurAdresse = v.mode === "static" && !membreSimple && Object.keys(refusAdresse(v)).length > 0;
  const enregistrer = () => {
    setEssaye(true);
    if (erreurAdresse || erreurMac || ((macRequise || v.groupe) && !v.mac)) return;
    valider({ ...v, vlan: principale || v.groupe ? "" : v.vlan, mode: membreSimple && v.mode === "static" ? "dhcp" : v.mode }, principale);
  };
  const aideMac = principale ? "Vide : la carte qui a démarré par le réseau." : "Le numéro unique de la carte. L’inventaire de l’appareil l’indique.";
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{c ? "Régler la carte réseau" : "Ajouter une carte réseau"}</LayerDialog.Title>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Checkbox label="C’est la carte de démarrage, celle qui parle à PXE Tools" checked={principale} disabled={depart} onCheckedChange={(x) => setPrincipale(Boolean(x))} />
          {proposees.length > 0
            ? <Select label="Carte" className="w-full" value={v.mac} onValueChange={(x) => changer({ mac: String(x) })} items={{ "": principale ? "Celle qui a démarré par le réseau" : "À choisir", ...Object.fromEntries(proposees) }} {...(erreurMac ? { error: erreurMac } : { description: "Les cartes de l’appareil de référence." })} />
            : <Input label={principale ? "Adresse MAC (facultatif)" : "Adresse MAC"} className="font-mono" placeholder="02:00:00:00:00:01" value={v.mac} onChange={(e) => changer({ mac: e.target.value.trim().toLowerCase() })} spellCheck={false} {...(erreurMac ? { error: erreurMac, "aria-invalid": true } : { description: aideMac })} />}
          {!membreSimple && <Select label="Adresse IPv4" className="w-full" value={v.mode} onValueChange={(x) => changer({ mode: x as CarteReseau["mode"] })} items={principale || v.groupe ? { dhcp: MODES.dhcp, static: MODES.static } : MODES} />}
          {v.mode === "static" && !membreSimple && <ChampsAdresse v={v} changer={changer} montrer={essaye} />}
          <Collapsible.Root open={avance} onOpenChange={setAvance}>
            <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Réseau virtuel et cartes réunies</Button>} />
            <Collapsible.Panel>
              <div className="flex flex-col gap-5 pt-3">
                {!principale && !v.groupe && <Input label="Numéro de réseau virtuel, ou VLAN (facultatif)" inputMode="numeric" value={v.vlan} onChange={(e) => changer({ vlan: e.target.value.trim() })} {...(v.vlan && !(/^\d+$/.test(v.vlan) && Number(v.vlan) >= 1 && Number(v.vlan) <= 4094) ? { error: "De 1 à 4094.", "aria-invalid": true } : { description: "Plusieurs réseaux séparés sur le même câble. Votre commutateur fixe ce numéro." })} />}
                <Input label="Réunir avec d’autres cartes (facultatif)" className="font-mono" placeholder={groupes[0] ?? "bond0"} value={v.groupe} onChange={(e) => changer({ groupe: e.target.value.trim(), ...(v.mode === "disabled" ? { mode: "dhcp" as const } : {}) })} spellCheck={false} description="Donnez le même nom de groupe à deux cartes ou plus : elles se comportent comme une seule (agrégation)." />
                {v.groupe && <Checkbox label="Cette carte porte l’adresse du groupe" checked={v.porteuse} onCheckedChange={(x) => changer({ porteuse: Boolean(x) })} />}
                {v.groupe && v.porteuse && <Select label="Partage entre les cartes" className="w-full" value={v.repartition} onValueChange={(x) => changer({ repartition: String(x) })} items={REPARTITIONS} />}
              </div>
            </Collapsible.Panel>
          </Collapsible.Root>
          {c && <Button size="sm" variant="secondary-destructive" className="self-start" onClick={retirer}>Retirer cette carte</Button>}
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler"><LayerDialog.Action onClick={enregistrer}>{c ? "Appliquer" : "Ajouter"}</LayerDialog.Action></LayerDialog.Actions>
    </LayerDialog.Content>
  );
}
