/**
 * L’indicateur de chargement de Kumo, animé par la feuille de style. L’original anime son trait dans le SVG, ce que
 * Firefox applique comme un style en ligne : la politique de contenu le refuse à chaque image.
 * `vite.config.ts` le met à la place de l’original partout, y compris dans les composants de Kumo, d’où le nom exporté.
 */
import { cn } from "@cloudflare/kumo/utils";

const TAILLES = { sm: 16, base: 24, lg: 32 };

interface PropsIndicateur {
  className?: string;
  size?: keyof typeof TAILLES | number;
  "aria-label"?: string;
  "aria-hidden"?: boolean | "true" | "false";
}

export function Indicateur({ className, size = "base", "aria-label": nom = "Chargement", "aria-hidden": cache }: PropsIndicateur) {
  const cote = typeof size === "number" ? size : TAILLES[size];
  return (
    <svg width={cote} height={cote} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" {...(cache ? { "aria-hidden": true } : { role: "status", "aria-label": nom })} className={cn("animate-spin motion-reduce:animate-none", className)}>
      <circle cx="12" cy="12" r="9.5" opacity=".1" />
      <circle cx="12" cy="12" r="9.5" strokeDasharray="42 150" />
    </svg>
  );
}

export { Indicateur as t };
