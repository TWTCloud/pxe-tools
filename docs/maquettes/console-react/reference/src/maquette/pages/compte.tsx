import { Button, Checkbox, ClipboardText, DropdownMenu, Input, LayerDialog, Select, SensitiveInput } from "@cloudflare/kumo";
import { ArrowsClockwiseIcon, DotsThreeIcon, PlusIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Carte, Confirmation, EnTete, Page } from "../composants.tsx";
import { annoncer } from "../magasin.ts";
import { useRoute } from "../route.ts";

export function Compte() {
  const { segments } = useRoute();
  useEffect(() => {
    if (segments[1] === "jetons") document.getElementById("jetons")?.scrollIntoView({ block: "center" });
  }, [segments]);
  return (
    <Page className="max-w-[856px]">
      <EnTete titre="Mon compte" texte="Compte « admin », administrateur de PXE Tools." />
      <div className="flex flex-col gap-7">
        <MotDePasse />
        <Jetons />
      </div>
    </Page>
  );
}

function MotDePasse() {
  const vide = { actuel: "", nouveau: "", encore: "" };
  const [v, setV] = useState(vide);
  const [essaye, setEssaye] = useState(false);
  const erreurs = { actuel: v.actuel ? undefined : "Saisissez votre mot de passe actuel.", nouveau: v.nouveau.length >= 12 ? undefined : "12 caractères au minimum.", encore: v.encore === v.nouveau ? undefined : "Les deux mots de passe sont différents." };
  const montrer = (e: string | undefined) => (essaye && e ? { error: e } : {});
  return (
    <Carte titre="Mot de passe">
      <form className="flex max-w-md flex-col gap-4" noValidate onSubmit={(e) => { e.preventDefault(); setEssaye(true); if (Object.values(erreurs).some(Boolean)) return; setV(vide); setEssaye(false); annoncer("Mot de passe changé", "Vos autres sessions sont fermées."); }}>
        <SensitiveInput label="Mot de passe actuel" value={v.actuel} onValueChange={(x) => setV({ ...v, actuel: x })} autoComplete="current-password" {...montrer(erreurs.actuel)} />
        <SensitiveInput label="Nouveau mot de passe" value={v.nouveau} onValueChange={(x) => setV({ ...v, nouveau: x })} autoComplete="new-password" {...(essaye && erreurs.nouveau ? {} : { description: "12 caractères au minimum." })} {...montrer(erreurs.nouveau)} />
        <SensitiveInput label="Le même, encore une fois" value={v.encore} onValueChange={(x) => setV({ ...v, encore: x })} autoComplete="new-password" {...montrer(erreurs.encore)} />
        <Button type="submit" variant="secondary" className="self-start">Changer le mot de passe</Button>
      </form>
    </Carte>
  );
}

interface Jeton { nom: string; fin: string; vu: string; droits: string[] }

const DUREES = { "1": "24 heures", "7": "7 jours", "30": "30 jours (conseillé)", "90": "90 jours", jamais: "Sans expiration" };
const DROITS = ["Consulter les appareils", "Consulter l’activité", "Programmer les installations", "Redémarrer et arrêter les appareils", "Gérer les systèmes et les modèles", "Modifier les réglages"];

function Jetons() {
  const [jetons, setJetons] = useState<Jeton[]>([{ nom: "Suivi du parc", fin: "Expire le 22 mars 2027", vu: "Utilisé hier à 22:00", droits: DROITS.slice(0, 2) }]);
  const [creation, setCreation] = useState(false);
  const [nom, setNom] = useState("");
  const [duree, setDuree] = useState("30");
  const [droits, setDroits] = useState<string[]>(DROITS.slice(0, 1));
  const [cree, setCree] = useState<string | null>(null);
  const [retrait, setRetrait] = useState<Jeton | null>(null);
  const [renouveler, setRenouveler] = useState<Jeton | null>(null);
  const fermer = () => { setCreation(false); setNom(""); setCree(null); setDroits(DROITS.slice(0, 1)); };
  const creer = () => {
    setJetons((l) => [...l, { nom: nom.trim(), fin: duree === "jamais" ? "Sans expiration" : `Expire dans ${DUREES[duree as keyof typeof DUREES].replace(" (conseillé)", "")}`, vu: "Jamais utilisé", droits: DROITS.filter((d) => droits.includes(d)) }]);
    setCree(EXEMPLE);
  };
  return (
    <div id="jetons">
      <Carte titre="Jetons d’accès (API)" corps="p-0" commande={<Button size="sm" variant="secondary" icon={PlusIcon} onClick={() => setCreation(true)}>Créer un jeton</Button>}>
        <p className="m-0 px-4 py-3.5 text-base text-pretty text-kumo-subtle">Un jeton permet à un programme d’utiliser PXE Tools à votre place, sans connaître votre mot de passe.</p>
        {jetons.map((j) => (
          <div key={j.nom} className="flex items-center justify-between gap-3 border-t border-kumo-hairline px-4 py-3">
            <div className="min-w-0">
              <div className="text-base font-medium">{j.nom}</div>
              <div className="text-sm text-pretty text-kumo-subtle">{j.fin}. {j.vu}.</div>
              <div className="text-sm text-pretty text-kumo-subtle">{j.droits.join(", ")}</div>
            </div>
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="ghost" size="sm" shape="square" aria-label={`Actions pour ${j.nom}`}><DotsThreeIcon size={18} weight="bold" /></Button>} />
              <DropdownMenu.Content className="min-w-48">
                <DropdownMenu.Item icon={ArrowsClockwiseIcon} onClick={() => setRenouveler(j)}>Renouveler…</DropdownMenu.Item>
                <DropdownMenu.Separator />
                <DropdownMenu.Item icon={ProhibitIcon} variant="danger" onClick={() => setRetrait(j)}>Révoquer…</DropdownMenu.Item>
              </DropdownMenu.Content>
            </DropdownMenu>
          </div>
        ))}
        {jetons.length === 0 && <p className="m-0 border-t border-kumo-hairline px-4 py-6 text-base text-kumo-subtle">Aucun jeton.</p>}
      </Carte>
      <LayerDialog.Root open={creation} onOpenChange={(o) => !o && fermer()}>
        <LayerDialog.Content closeLabel="Fermer">
          <LayerDialog.Title>{cree ? "Copiez votre jeton maintenant" : "Créer un jeton"}</LayerDialog.Title>
          <LayerDialog.Description>{cree ? "Il ne sera plus jamais affiché. Rangez-le dans un endroit sûr." : "Donnez-lui seulement les droits dont le programme a besoin."}</LayerDialog.Description>
          <LayerDialog.Body>
            {cree ? <ClipboardText text={cree} labels={{ copyAction: "Copier le jeton" }} tooltip={{ text: "Copier", copiedText: "Copié" }} /> : (
              <div className="flex flex-col gap-5">
                <Input label="Nom du jeton" placeholder="Suivi du parc" value={nom} onChange={(e) => setNom(e.target.value)} />
                <Select label="Valable pendant" className="w-full" value={duree} onValueChange={(v) => setDuree(String(v))} items={DUREES} />
                <Checkbox.Group legend="Droits" value={droits} allValues={DROITS} onValueChange={setDroits}>
                  {DROITS.map((d) => <Checkbox.Item key={d} value={d} label={d} />)}
                </Checkbox.Group>
              </div>
            )}
          </LayerDialog.Body>
          <LayerDialog.Actions dismissLabel={cree ? "Fermer" : "Annuler"}>
            {cree ? <LayerDialog.Action onClick={fermer}>J’ai copié le jeton</LayerDialog.Action> : <LayerDialog.Action disabled={!nom.trim() || droits.length === 0} onClick={creer}>Créer le jeton</LayerDialog.Action>}
          </LayerDialog.Actions>
        </LayerDialog.Content>
      </LayerDialog.Root>
      <Confirmation ouvert={renouveler !== null} fermer={() => setRenouveler(null)} titre={`Renouveler « ${renouveler?.nom ?? ""} » ?`} texte="Un nouveau jeton remplace l’ancien, qui cesse aussitôt de fonctionner. Ses droits et sa date d’expiration ne changent pas." action="Renouveler" surAction={() => { setCree(EXEMPLE); setCreation(true); }} />
      <Confirmation ouvert={retrait !== null} fermer={() => setRetrait(null)} danger titre={`Révoquer « ${retrait?.nom ?? ""} » ?`} texte="Le programme qui utilise ce jeton perdra aussitôt l’accès à PXE Tools." action="Révoquer" surAction={() => { setJetons((l) => l.filter((j) => j !== retrait)); annoncer("Jeton révoqué", retrait?.nom); }} />
    </div>
  );
}

const EXEMPLE = "pxe_exemple_0000000000000000000000";
