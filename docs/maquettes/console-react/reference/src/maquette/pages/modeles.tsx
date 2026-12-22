import { Button, DropdownMenu, Input, LayerCard, LayerDialog, Select, SensitiveInput, Table } from "@cloudflare/kumo";
import { CaretDownIcon, CopyIcon, DotsThreeIcon, FileArrowUpIcon, GitBranchIcon, PencilSimpleIcon, PlusIcon, TrashIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Confirmation, EnTete, LogoFamille, Page } from "../composants.tsx";
import type { Modele } from "../donnees.ts";
import { annoncer, modifier, useMaquette } from "../magasin.ts";

type Edition = { modele: Modele | null; famille: Modele["famille"] };

export function Modeles() {
  const { modeles } = useMaquette();
  const [edition, setEdition] = useState<Edition | null>(null);
  const [suppression, setSuppression] = useState<Modele | null>(null);
  const dupliquer = (m: Modele) => {
    modifier((e) => ({ modeles: [...e.modeles, { ...m, id: `m-${Date.now()}`, nom: `${m.nom} (copie)`, utilisations: 0, modifie: "à l’instant" }] }));
    annoncer("Modèle dupliqué", m.nom);
  };
  const menu = (m: Modele) => (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${m.nom}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
      <DropdownMenu.Content className="min-w-48">
        <DropdownMenu.Item icon={PencilSimpleIcon} onClick={() => setEdition({ modele: m, famille: m.famille })}>Modifier…</DropdownMenu.Item>
        <DropdownMenu.Item icon={CopyIcon} onClick={() => dupliquer(m)}>Dupliquer</DropdownMenu.Item>
        <DropdownMenu.Separator />
        <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => setSuppression(m)}>Supprimer…</DropdownMenu.Item>
      </DropdownMenu.Content>
    </DropdownMenu>
  );

  return (
    <Page>
      <EnTete
        titre="Modèles d’installation"
        texte="Des réglages préparés une fois pour toutes : compte, mot de passe, disques, logiciels. Vous les choisissez au moment d’installer Debian ou Windows."
        actions={
          <>
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="secondary">Importer<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
              <DropdownMenu.Content>
                <DropdownMenu.Item icon={FileArrowUpIcon} onClick={() => annoncer("Maquette", "Le choix du fichier JSON s’ouvrirait ici.", "info")}>Depuis un fichier (JSON)</DropdownMenu.Item>
                <DropdownMenu.Item icon={GitBranchIcon} onClick={() => annoncer("Maquette", "Le branchement à un dépôt Git s’ouvrirait ici.", "info")}>Depuis un dépôt Git</DropdownMenu.Item>
              </DropdownMenu.Content>
            </DropdownMenu>
            <Button variant="primary" icon={PlusIcon} onClick={() => setEdition({ modele: null, famille: "debian" })}>Créer un modèle</Button>
          </>
        }
      />
      <LayerCard>
        <LayerCard.Primary className="@container gap-0 overflow-hidden p-0">
          {modeles.length === 0 ? <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">Aucun modèle. Il en faut un pour installer Debian.</p> : (
            <>
              <Table className="tableau @max-[700px]:hidden">
                <Table.Header variant="compact">
                  <Table.Row><Table.Head>Modèle</Table.Head><Table.Head>Système</Table.Head><Table.Head>Compte créé</Table.Head><Table.Head>Installations</Table.Head><Table.Head>Modifié</Table.Head><Table.Head><span className="sr-only">Actions</span></Table.Head></Table.Row>
                </Table.Header>
                <Table.Body>
                  {modeles.map((m) => (
                    <Table.Row key={m.id}>
                      <Table.Cell>
                        <button type="button" onClick={() => setEdition({ modele: m, famille: m.famille })} className="block cursor-pointer rounded text-left font-medium text-kumo-default hover:underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{m.nom}</button>
                        <span className="block max-w-[440px] text-sm text-pretty text-kumo-subtle">{m.resume}</span>
                      </Table.Cell>
                      <Table.Cell><span className="flex items-center gap-2 whitespace-nowrap"><LogoFamille id={m.famille} taille={16} />{m.version}</span></Table.Cell>
                      <Table.Cell>{m.compte}</Table.Cell>
                      <Table.Cell><span className="chiffres">{m.utilisations}</span></Table.Cell>
                      <Table.Cell><span className="whitespace-nowrap text-kumo-subtle">{m.modifie}</span></Table.Cell>
                      <Table.Cell><span className="flex justify-end">{menu(m)}</span></Table.Cell>
                    </Table.Row>
                  ))}
                </Table.Body>
              </Table>
              <ul className="m-0 list-none p-0 @min-[700px]:hidden">
                {modeles.map((m) => (
                  <li key={m.id} className="flex items-start gap-3 border-t border-kumo-hairline py-3.5 pr-2 pl-4 first:border-t-0">
                    <LogoFamille id={m.famille} taille={20} className="mt-0.5" />
                    <div className="min-w-0 flex-1">
                      <span className="block text-base font-medium">{m.nom}</span>
                      <span className="block text-sm text-pretty text-kumo-subtle">{m.resume}</span>
                      <span className="mt-1 block text-sm text-kumo-subtle">{m.version}, compte « {m.compte} »</span>
                    </div>
                    {menu(m)}
                  </li>
                ))}
              </ul>
            </>
          )}
        </LayerCard.Primary>
      </LayerCard>
      <FenetreModele edition={edition} fermer={() => setEdition(null)} />
      <Confirmation ouvert={suppression !== null} fermer={() => setSuppression(null)} danger titre={`Supprimer le modèle « ${suppression?.nom ?? ""} » ?`} texte="Les appareils déjà installés ne sont pas touchés. Vous ne pourrez plus choisir ce modèle." action="Supprimer"
        surAction={() => { modifier((e) => ({ modeles: e.modeles.filter((x) => x.id !== suppression?.id) })); annoncer("Modèle supprimé", suppression?.nom); }} />
    </Page>
  );
}

function FenetreModele({ edition, fermer }: { edition: Edition | null; fermer: () => void }) {
  const [garde, setGarde] = useState<Edition | null>(edition);
  const [v, setV] = useState({ nom: "", famille: "debian", version: "Debian 13", compte: "", mdp: "", mdp2: "" });
  const [essaye, setEssaye] = useState(false);
  useEffect(() => {
    if (!edition) return;
    setGarde(edition);
    setEssaye(false);
    setV({ nom: edition.modele?.nom ?? "", famille: edition.famille, version: edition.modele?.version ?? "Debian 13", compte: edition.modele?.compte ?? "", mdp: "", mdp2: "" });
  }, [edition]);
  const existant = garde?.modele ?? null;
  const changer = (c: Partial<typeof v>) => setV((x) => ({ ...x, ...c }));
  const erreurs = {
    nom: v.nom.trim() ? undefined : "Donnez un nom au modèle. Exemple : Serveur standard",
    compte: /^[a-z_][a-z0-9_-]{0,31}$/.test(v.compte) ? undefined : "Minuscules sans accent et chiffres. Exemple : atelier",
    mdp: v.mdp.length >= 12 || (existant && !v.mdp) ? undefined : "12 caractères au minimum.",
    mdp2: v.mdp === v.mdp2 ? undefined : "Les deux mots de passe sont différents.",
  };
  const montrer = (e: string | undefined) => (essaye && e ? { error: e, "aria-invalid": true } : {});
  const enregistrer = () => {
    setEssaye(true);
    if (Object.values(erreurs).some(Boolean)) return;
    const base = { nom: v.nom.trim(), compte: v.compte, version: v.version, famille: v.version.startsWith("Windows") ? ("windows" as const) : ("debian" as const), modifie: "à l’instant" };
    modifier((e) => ({
      modeles: existant ? e.modeles.map((m) => (m.id === existant.id ? { ...m, ...base } : m)) : [...e.modeles, { ...base, id: `m-${Date.now()}`, resume: base.famille === "windows" ? "Français, compte local." : "Disque entier, adresse automatique (DHCP), accès SSH.", utilisations: 0 }],
    }));
    fermer();
    annoncer(existant ? "Modèle enregistré" : "Modèle créé", base.nom);
  };
  return (
    <LayerDialog.Root open={edition !== null} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>{existant ? `Modifier « ${existant.nom} »` : "Créer un modèle"}</LayerDialog.Title>
        <LayerDialog.Description>L’essentiel suffit pour commencer. Le disque entier est utilisé et l’adresse est donnée par votre routeur.</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-5">
            <Input label="Nom du modèle" value={v.nom} onChange={(e) => changer({ nom: e.target.value })} placeholder="Serveur standard" {...montrer(erreurs.nom)} />
            <Select label="Système" className="w-full" value={v.version} onValueChange={(x) => changer({ version: String(x) })} items={{ "Debian 13": "Debian 13 (conseillé)", "Debian 12": "Debian 12, version précédente", "Windows 11": "Windows 11" }} />
            <Input label="Compte à créer" value={v.compte} onChange={(e) => changer({ compte: e.target.value.trim() })} placeholder="atelier" autoCapitalize="none" spellCheck={false} {...(essaye && erreurs.compte ? {} : { description: "Ce compte pourra administrer l’appareil." })} {...montrer(erreurs.compte)} />
            <SensitiveInput label={existant ? "Nouveau mot de passe" : "Mot de passe"} value={v.mdp} onValueChange={(x) => changer({ mdp: x })} autoComplete="new-password" {...(essaye && erreurs.mdp ? {} : { description: existant ? "Laissez vide pour garder l’actuel." : "12 caractères au minimum." })} {...montrer(erreurs.mdp)} />
            {(!existant || v.mdp) && <SensitiveInput label="Le même mot de passe" value={v.mdp2} onValueChange={(x) => changer({ mdp2: x })} autoComplete="new-password" {...montrer(erreurs.mdp2)} />}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action onClick={enregistrer}>{existant ? "Enregistrer" : "Créer le modèle"}</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
