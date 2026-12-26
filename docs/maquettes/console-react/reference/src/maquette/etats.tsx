/** Ce que partagent les parcours plein écran : le choix de l’état à montrer, les attentes, les coupures. */
import { Banner, DropdownMenu, Loader, cn } from "@cloudflare/kumo";
import { CheckCircleIcon, FlaskIcon, WarningOctagonIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { remplacer, useRoute } from "./route.ts";

export interface SituationMontree { chemin: string; libelle: string }

/** Les états qu’un clic ne suffit pas à atteindre : cette commande n’existe que dans la maquette. */
export function SelecteurEtat({ groupes }: { groupes: { titre: string; etats: SituationMontree[] }[] }) {
  const { chemin, parametres } = useRoute();
  const etat = parametres.get("etat");
  const ici = etat ? `${chemin}?etat=${etat}` : chemin;
  const libelle = groupes.flatMap((g) => g.etats).find((e) => e.chemin === ici)?.libelle ?? "état";
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger
        render={
          <button type="button" className="inline-flex h-7 min-w-0 cursor-pointer items-center gap-1.5 rounded-md border border-dashed border-kumo-line px-2 text-xs text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
            <FlaskIcon size={13} className="shrink-0" /><span className="max-w-44 truncate">Maquette : {libelle.toLowerCase()}</span>
          </button>
        }
      />
      <DropdownMenu.Content align="end" className="max-h-[70dvh] min-w-64 overflow-y-auto">
        {groupes.map((g) => (
          <DropdownMenu.Group key={g.titre}>
            <DropdownMenu.Label>{g.titre}</DropdownMenu.Label>
            {g.etats.map((e) => <DropdownMenu.Item key={e.chemin} selected={e.chemin === ici} onClick={() => remplacer(e.chemin)}>{e.libelle}</DropdownMenu.Item>)}
          </DropdownMenu.Group>
        ))}
      </DropdownMenu.Content>
    </DropdownMenu>
  );
}

export interface Phase { titre: string; etat: "faite" | "encours" | "attente" | "echec"; detail?: ReactNode }

/** Une attente découpée en étapes : ce qui est fait, ce qui se passe, ce qui reste. */
export function Phases({ phases }: { phases: Phase[] }) {
  return (
    <ol className="m-0 list-none overflow-hidden rounded-xl p-0 ring ring-kumo-hairline">
      {phases.map((p) => (
        <li key={p.titre} aria-current={p.etat === "encours" ? "step" : undefined} className="flex gap-3 border-t border-kumo-hairline px-4 py-3 text-base first:border-t-0">
          <span className="flex h-6 w-5 shrink-0 items-center justify-center">
            {p.etat === "faite" ? <CheckCircleIcon size={18} weight="fill" className="text-kumo-success" aria-label="Fait" />
              : p.etat === "echec" ? <WarningOctagonIcon size={18} weight="fill" className="text-kumo-danger" aria-label="Échec" />
              : p.etat === "encours" ? <Loader size={16} aria-label="En cours" />
              : <span className="size-2 rounded-full bg-kumo-fill" />}
          </span>
          <div className="min-w-0 flex-1">
            <div className={cn("leading-6", p.etat === "encours" || p.etat === "echec" ? "font-medium text-kumo-default" : "text-kumo-subtle")}>{p.titre}</div>
            {p.detail && <div className="text-sm text-pretty text-kumo-subtle">{p.detail}</div>}
          </div>
        </li>
      ))}
    </ol>
  );
}

/** Le serveur n’a pas répondu à un envoi : rien n’est perdu, on recommence au même endroit. */
export function SansReponse() {
  return <Banner className="mb-5" variant="error" title="Le serveur ne répond pas" description="Vos réponses sont encore ici. Vérifiez que le serveur est allumé et joignable, puis recommencez." />;
}
