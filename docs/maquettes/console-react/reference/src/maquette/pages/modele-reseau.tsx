/** Le réseau d’un modèle Debian : automatique, une adresse fixe, ou carte par carte. */
import { Button, Checkbox, Collapsible, Input, LayerDialog, Radio, Select, cn } from "@cloudflare/kumo";
import { CaretRightIcon, PlusIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Carte } from "../composants.tsx";
import type { Appareil } from "../donnees.ts";
import { nomAppareil, useMaquette } from "../magasin.ts";
import { REPARTITIONS, carteReseau, refusAdresse, refusCartes, type CarteReseau, type ReglagesModele } from "../recette.ts";
import { ChoixReference, Problemes } from "./modele-disques.tsx";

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

export function EditeurReseau({ r, changer }: { r: ReglagesModele; changer: (c: Partial<ReglagesModele>) => void }) {
  const { appareils } = useMaquette();
  const [ouverte, setOuverte] = useState<number | null>(null);
  const reference = appareils.find((a) => a.id === r.reference);
  const refus = r.reseau === "cartes" ? refusCartes(r.cartes, r.principale) : [];
  const enregistrer = (c: CarteReseau, principale: boolean) => {
    const rang = ouverte === null || ouverte < 0 ? r.cartes.length : ouverte;
    const cartes = r.cartes.length === rang ? [...r.cartes, c] : r.cartes.map((x, i) => (i === rang ? c : x));
    changer({ cartes, principale: principale ? rang : r.principale });
    setOuverte(null);
  };
  const retirer = () => {
    const rang = ouverte ?? 0;
    changer({ cartes: r.cartes.filter((_, i) => i !== rang), principale: rang === r.principale ? 0 : rang < r.principale ? r.principale - 1 : r.principale });
    setOuverte(null);
  };
  return (
    <div className="flex flex-col gap-5">
      <Radio.Group legend="Comment l’appareil obtient-il son adresse ?" appearance="card" value={r.reseau} onValueChange={(v) => changer({ reseau: v as ReglagesModele["reseau"], ...(v === "cartes" && r.cartes.length === 0 ? { cartes: [carteReseau()], principale: 0 } : {}) })}>
        <Radio.Item value="dhcp" label="Automatiquement (conseillé)" description="Votre routeur la donne (DHCP)." />
        <Radio.Item value="fixe" label="Une adresse fixe" description="Toujours la même. Le modèle ne sert alors qu’à un appareil à la fois." />
        <Radio.Item value="cartes" label="Régler chaque carte réseau" description="Pour un appareil qui en a plusieurs : adresses différentes, réseaux virtuels, cartes réunies." />
      </Radio.Group>
      {r.reseau === "fixe" && <ChampsAdresse v={r.fixe} changer={(c) => changer({ fixe: { ...r.fixe, ...c } })} montrer={false} />}
      {r.reseau === "cartes" && (
        <>
          <ChoixReference valeur={r.reference} changer={(id) => changer({ reference: id })} quoi="ses cartes réseau" />
          <Problemes titre="À corriger avant d’enregistrer" liste={refus} />
          <Carte titre="Cartes réseau" corps="p-0" pied={<Button size="sm" variant="ghost" icon={PlusIcon} className="-ml-2.5" onClick={() => setOuverte(-1)}>Ajouter une carte</Button>}>
            <ul className="m-0 list-none p-0">
              {r.cartes.map((c, i) => (
                <li key={i} className="border-t border-kumo-hairline first:border-t-0">
                  <button type="button" onClick={() => setOuverte(i)} className="flex min-h-14 w-full cursor-pointer items-center gap-3 px-4 py-2.5 text-left hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
                    <span className="min-w-0 flex-1">
                      <span className="block text-base font-medium">{i === r.principale ? "Carte de démarrage" : `Carte ${i + 1}`}{c.mac && <span className="donnee ml-2 font-normal text-kumo-subtle">{c.mac}</span>}</span>
                      <span className="block text-sm text-pretty text-kumo-subtle">{resumeCarte(c)}</span>
                    </span>
                    <CaretRightIcon size={12} className="shrink-0 text-kumo-subtle" />
                  </button>
                </li>
              ))}
              {r.cartes.length === 0 && <li className="px-4 py-4 text-base text-kumo-subtle">Aucune carte : l’adresse sera automatique.</li>}
            </ul>
          </Carte>
        </>
      )}
      <LayerDialog.Root open={ouverte !== null} onOpenChange={(o) => !o && setOuverte(null)}>
        {ouverte !== null && <FenetreCarte c={r.cartes[ouverte]} principale={ouverte === r.principale || r.cartes.length === 0} reference={reference} groupes={[...new Set(r.cartes.map((c) => c.groupe).filter(Boolean))]} valider={enregistrer} retirer={retirer} />}
      </LayerDialog.Root>
    </div>
  );
}

function resumeCarte(c: CarteReseau): string {
  if (c.groupe && !c.porteuse) return `Réunie dans « ${c.groupe} »`;
  const adresse = c.mode === "static" ? `Adresse fixe ${c.ip || "à compléter"}/${c.prefixe}` : MODES[c.mode];
  return [adresse, c.vlan && `réseau virtuel ${c.vlan}`, c.groupe && `porte l’adresse de « ${c.groupe} »`].filter(Boolean).join(", ");
}

function FenetreCarte({ c, principale: depart, reference, groupes, valider, retirer }: { c: CarteReseau | undefined; principale: boolean; reference: Appareil | undefined; groupes: string[]; valider: (c: CarteReseau, principale: boolean) => void; retirer: () => void }) {
  const [v, setV] = useState(c ?? carteReseau());
  const [principale, setPrincipale] = useState(depart);
  const [avance, setAvance] = useState(Boolean(c?.vlan || c?.groupe));
  const [essaye, setEssaye] = useState(false);
  const changer = (x: Partial<CarteReseau>) => setV((y) => ({ ...y, ...x }));
  const proposees = reference?.reseau.map((n) => [n.mac, `${n.nom}, ${n.mac}`]) ?? [];
  if (v.mac && reference && !proposees.some(([m]) => m === v.mac)) proposees.push([v.mac, `${v.mac}, absente de cet appareil`]);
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
          <Checkbox label="C’est la carte de démarrage, celle qui parle à TWT Deploy" checked={principale} disabled={depart} onCheckedChange={(x) => setPrincipale(Boolean(x))} />
          {reference
            ? <Select label="Carte" className="w-full" value={v.mac} onValueChange={(x) => changer({ mac: String(x) })} items={{ "": principale ? "Celle qui a démarré par le réseau" : "À choisir", ...Object.fromEntries(proposees) }} {...(erreurMac ? { error: erreurMac } : { description: `Les cartes de ${nomAppareil(reference)}.` })} />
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
