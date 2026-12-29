/** Ce que le serveur va chercher lui-même chez l’éditeur : DVD Red Hat ou évaluation de Windows Server. */
import { Banner, Checkbox, Input, Select } from "@cloudflare/kumo";
import type { SaisieMedia } from "../api/media.ts";
import { nomProcesseur } from "../api/systemes-prets.ts";
import type { EtatCatalogue, OffresMedias } from "../api/types.ts";

interface PropsChoix {
  saisie: SaisieMedia;
  changer: (c: Partial<SaisieMedia>) => void;
}

const ETATS: Partial<Record<EtatCatalogue, string>> = {
  pending: "En attente", downloading: "Téléchargement en cours", preparing: "Préparation en cours",
  downloaded: "Sur ce serveur", other_languages: "Présente dans une autre langue", failed: "Le dernier essai a échoué",
};

const basculer = (choisis: string[], valeur: string) =>
  choisis.includes(valeur) ? choisis.filter((v) => v !== valeur) : [...choisis, valeur];

function Choix({ nom, precision, etat, bloque, coche, surChoix }: {
  nom: string; precision?: string | null; etat: EtatCatalogue; bloque: boolean; coche: boolean; surChoix: () => void;
}) {
  return (
    <li className="flex items-center justify-between gap-3 border-t border-kumo-hairline py-2 first:border-t-0">
      <Checkbox label={precision ? `${nom} · ${precision}` : nom} checked={coche} disabled={bloque} onCheckedChange={surChoix} />
      {ETATS[etat] && <span className="shrink-0 text-sm text-kumo-subtle">{ETATS[etat]}</span>}
    </li>
  );
}

export function ChoixRedHat({ offres, saisie, changer }: PropsChoix & { offres: OffresMedias }) {
  return (
    <>
      <ul aria-label="DVD Red Hat Enterprise Linux" className="m-0 list-none p-0">
        {offres.redhat.map((dvd) => (
          <Choix
            key={dvd.key} nom={`RHEL ${dvd.version} · ${nomProcesseur(dvd.arch)}`} precision={dvd.size} etat={dvd.state}
            bloque={dvd.state === "downloaded" || dvd.state === "pending" || dvd.state === "preparing"}
            coche={saisie.dvds.includes(dvd.key)} surChoix={() => changer({ dvds: basculer(saisie.dvds, dvd.key) })}
          />
        ))}
      </ul>
      <Input
        label="Jeton API Red Hat" type="password" className="font-mono" value={saisie.jeton} maxLength={4096}
        onChange={(e) => changer({ jeton: e.target.value })} autoComplete="off" spellCheck={false}
        description="Il reste chiffré sur le serveur jusqu’au démarrage de la tâche."
      />
      <p className="m-0 text-sm text-pretty text-kumo-subtle">
        Le jeton se génère sur la <a className="text-kumo-link" href="https://access.redhat.com/management/api" target="_blank" rel="noreferrer">page des jetons API Red Hat</a>, avec un compte autorisé à télécharger RHEL. Prévoyez de l’espace pour le DVD et les fichiers extraits.
      </p>
      <p className="m-0 text-sm text-pretty text-kumo-subtle">
        Pour RHEL 10, importez le DVD amd64 ou arm64 et saisissez son empreinte SHA-256, disponible après connexion au <a className="text-kumo-link" href="https://access.redhat.com/downloads/" target="_blank" rel="noreferrer">portail Red Hat</a>.
      </p>
    </>
  );
}

export function ChoixEvaluation({ offres, saisie, changer }: PropsChoix & { offres: OffresMedias }) {
  const { versions, languages } = offres.evaluation;
  // Une seule langue pour toutes les versions cochées.
  const communes = languages.filter(({ code }) => versions.every((v) => !saisie.versions.includes(v.version) || v.languages.includes(code)));
  return (
    <>
      <ul aria-label="Versions d’évaluation de Windows Server" className="m-0 list-none p-0">
        {versions.map((v) => (
          <Choix
            key={v.version} nom={`Windows Server ${v.version}`} etat={v.state} bloque={v.state === "downloaded"}
            coche={saisie.versions.includes(v.version)} surChoix={() => changer({ versions: basculer(saisie.versions, v.version) })}
          />
        ))}
      </ul>
      <Select
        label="Langue" className="w-full" value={saisie.langue} onValueChange={(v) => changer({ langue: String(v) })}
        items={Object.fromEntries(communes.map(({ code, label }) => [code, label]))}
      />
      <p className="m-0 text-sm text-pretty text-kumo-subtle">
        Environ 8 Go pour 2025 et 5 Go pour 2022. Chaque ISO contient les éditions Standard et Datacenter, en Server Core et avec Expérience de bureau.
      </p>
      <Banner size="sm" title="L’évaluation est réservée aux essais pendant 180 jours. Activez-la en ligne dans les 10 jours. Pour la production, importez votre propre ISO." />
    </>
  );
}
