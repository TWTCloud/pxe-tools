import { Button } from "@cloudflare/kumo";
import { useState, type ReactNode } from "react";

/** Un bouton qui écrit sans fenêtre : grisé le temps de l’envoi. */
export function BoutonEnvoi({ envoyer, variant, children }: { envoyer: () => Promise<unknown>; variant: "secondary" | "ghost"; children: ReactNode }) {
  const [envoi, setEnvoi] = useState(false);
  return (
    <Button size="sm" variant={variant} disabled={envoi} onClick={() => { setEnvoi(true); void envoyer().finally(() => setEnvoi(false)); }}>
      {children}
    </Button>
  );
}

// Kumo garde les actions à droite du texte, qui devient une colonne illisible sur un téléphone.
export const EMPILEE = "max-sm:[&>div]:flex-col max-sm:[&>div]:items-start max-sm:[&>div]:gap-3";
