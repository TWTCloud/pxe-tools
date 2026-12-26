/** La mise en page commune aux sections des réglages. */
import { Button, Collapsible, Loader, cn } from "@cloudflare/kumo";
import { CaretRightIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { Carte } from "../composants.tsx";
import { SECTIONS } from "../pages/sections.ts";

export function Section({ id, commande, children, corps }: { id: string; commande?: ReactNode; children: ReactNode; corps?: string }) {
  return (
    <section id={`s-${id}`} className="scroll-mt-6">
      <Carte titre={SECTIONS.find((s) => s.id === id)?.titre} commande={commande} {...(corps ? { corps } : {})}>{children}</Carte>
    </section>
  );
}

/** Une ligne de réglage : intitulé et explication à gauche, commande à droite. */
export function Ligne({ titre, texte, children }: { titre: ReactNode; texte?: ReactNode; children?: ReactNode }) {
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

export function Depliable({ titre, ouvertAuDepart = false, children }: { titre: string; ouvertAuDepart?: boolean; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(ouvertAuDepart);
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
      <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{titre}</Button>} />
      <Collapsible.Panel><div className="flex flex-col gap-4 pt-3 pb-1">{children}</div></Collapsible.Panel>
    </Collapsible.Root>
  );
}

/** En attendant la première réponse du serveur, ou à sa place s’il refuse. */
export function Attente({ erreur }: { erreur: Error | undefined }) {
  return erreur ? <p role="alert" className="m-0 px-4 py-3.5 text-base text-kumo-danger">{erreur.message}</p> : <div data-attente className="flex justify-center py-6"><Loader aria-label="Chargement" /></div>;
}
