/** Les réglages, sur une seule page avec un sommaire. Seules les sections permises sont montrées. */
import { Select, TableOfContents } from "@cloudflare/kumo";
import { useEffect, type MouseEvent, type ReactNode } from "react";
import { useMoi, voit } from "../droits.ts";
import { Acces } from "../reglages/acces.tsx";
import { Danger, Decouverte, MenuDemarrage, Renvoi } from "../reglages/divers.tsx";
import { MisesAJour } from "../reglages/mises-a-jour.tsx";
import { DemarrageReseau } from "../reglages/reseau.tsx";
import { remplacer, useRoute } from "../route.ts";
import { Introuvable } from "./introuvable.tsx";
import { SECTIONS } from "./sections.ts";

const CONTENUS: Record<string, () => ReactNode> = {
  "demarrage-reseau": () => <DemarrageReseau />,
  "mises-a-jour": () => <MisesAJour />,
  comptes: () => <Renvoi id="comptes" adresse="/admin/access/users" texte="Comptes, droits et jetons." />,
  acces: () => <Acces />,
  decouverte: () => <Decouverte />,
  "menu-demarrage": () => <MenuDemarrage />,
  ansible: () => <Renvoi id="ansible" adresse="/settings/ansible" texte="Module, clés, playbooks et approbation des sources." />,
  danger: () => <Danger />,
};

export function Reglages() {
  const moi = useMoi();
  const demandee = useRoute().segments[1];
  const visibles = SECTIONS.filter((s) => voit(moi, ...s.rubriques));
  const active = visibles.some((s) => s.id === demandee) ? (demandee as string) : (visibles[0]?.id ?? "");

  // Le défilement agit sur le document après l’affichage ; aucun événement ne correspond à l’arrivée par un lien direct.
  useEffect(() => {
    if (demandee) document.getElementById(`s-${demandee}`)?.scrollIntoView({ block: "start" });
  }, [demandee]);

  if (moi && visibles.length === 0) return <Introuvable />;
  const viser = (id: string) => {
    remplacer(`/reglages/${id}`);
    document.getElementById(`s-${id}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
  };
  return (
    <>
      <header className="border-b border-kumo-hairline px-4 py-6 md:px-8 md:pt-8">
        <h1 className="m-0 font-heading text-[28px] leading-9 font-semibold tracking-[-0.02em]">Réglages</h1>
        <p className="mt-1.5 mb-0 text-base text-pretty text-kumo-subtle">Tout fonctionne avec les réglages d’origine. Changez seulement ce dont vous avez besoin.</p>
      </header>
      <div className="border-b border-kumo-hairline px-4 py-3 md:px-8 xl:hidden">
        <Select aria-label="Aller à une section" className="w-full sm:w-72" value={active} onValueChange={(v) => viser(String(v))} items={Object.fromEntries(visibles.map((s) => [s.id, s.titre]))} />
      </div>
      <div className="mx-auto grid w-full max-w-[1160px] items-start gap-x-14 px-4 py-6 md:px-8 md:py-8 xl:grid-cols-[minmax(0,792px)_220px]">
        <div className="flex min-w-0 flex-col gap-7">
          {visibles.map((s) => <div key={s.id}>{CONTENUS[s.id]?.()}</div>)}
        </div>
        <nav aria-label="Sommaire des réglages" className="sticky top-8 max-xl:hidden">
          <TableOfContents>
            <TableOfContents.List>
              {(["Essentiel", "Avancé"] as const).map((groupe) => (
                <TableOfContents.Group key={groupe} label={groupe}>
                  {visibles.filter((s) => s.groupe === groupe).map((s) => (
                    <TableOfContents.Item key={s.id} active={active === s.id} href={`#/reglages/${s.id}`} onClick={(e: MouseEvent) => { e.preventDefault(); viser(s.id); }}>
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
