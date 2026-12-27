/** Les pièces communes aux étapes de l’assistant d’installation. */
import { Button } from "@cloudflare/kumo";
import { ArrowLeftIcon } from "@phosphor-icons/react";
import { useEffect, useRef, type ReactNode } from "react";

export function CarteChoix({ titre, texte, children }: { titre: string; texte?: ReactNode; children: ReactNode }) {
  const reference = useRef<HTMLHeadingElement>(null);
  // Le focus est dans le DOM : à chaque étape, il revient au titre pour le clavier et le lecteur d’écran.
  useEffect(() => { reference.current?.focus({ preventScroll: true }); }, [titre]);
  return (
    <section className="rounded-2xl bg-kumo-base p-5 ring ring-kumo-line sm:p-7">
      <h2 ref={reference} tabIndex={-1} className="m-0 text-lg leading-6 font-semibold text-kumo-default outline-none">{titre}</h2>
      {texte && <p className="mt-1 mb-0 text-base text-pretty text-kumo-subtle">{texte}</p>}
      <div className="mt-6">{children}</div>
    </section>
  );
}

export function Retour({ vers, children }: { vers: () => void; children?: ReactNode }) {
  return (
    <div className="mt-7 flex items-center justify-between gap-3 max-sm:flex-col-reverse max-sm:items-stretch max-sm:[&>*]:w-full max-sm:[&>*]:justify-center">
      <Button type="button" variant="ghost" className="sm:-ml-3" onClick={vers}><ArrowLeftIcon size={16} />Retour</Button>
      {children}
    </div>
  );
}

export function Resume({ lignes }: { lignes: { libelle: string; valeur: ReactNode }[] }) {
  return (
    <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
      {lignes.map((l, rang) => (
        // Deux réglages fins peuvent porter le même libellé : le rang les distingue.
        <div key={rang} className="flex gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
          <dt className="w-28 shrink-0 text-kumo-subtle">{l.libelle}</dt>
          <dd className="m-0 min-w-0 flex-1 break-words text-kumo-default">{l.valeur}</dd>
        </div>
      ))}
    </dl>
  );
}
