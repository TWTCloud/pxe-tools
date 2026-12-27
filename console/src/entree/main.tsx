import { KumoLocaleProvider, TooltipProvider } from "@cloudflare/kumo";
// Kumo embarque sa propre copie de Base UI : seul son CSPProvider partage le même contexte.
import { CSPProvider } from "@cloudflare/kumo/primitives/csp-provider";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { appliquerTheme, themeAffiche } from "../theme.ts";
import { Entree } from "./entree.tsx";
import { codeDuLien, porteUnCode } from "./lien.ts";
import "../theme.css";

const suivreTheme = () => appliquerTheme(themeAffiche(new URLSearchParams()));
suivreTheme();
window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", suivreTheme);

// Le lien d’installation rouvert dans le même onglet ne change que le fragment : la page doit repartir de zéro.
window.addEventListener("hashchange", () => {
  if (porteUnCode(window.location.hash)) window.location.reload();
});
const duLien = codeDuLien(window.location.hash);
// Le code ne reste pas dans l’adresse affichée, ni dans ce que la touche Retour rouvre. À la connexion, `#code=` porte
// un code d’accès à transmettre, qui n’ouvre rien : il doit survivre à un rechargement.
if (window.location.pathname !== "/login" && porteUnCode(window.location.hash)) window.history.replaceState(window.history.state, "", window.location.pathname + window.location.search);

const racine = document.getElementById("root");
if (racine)
  createRoot(racine).render(
    <StrictMode>
      {/* La politique de contenu refuse tout élément <style> écrit par la page : sa règle est dans theme.css. */}
      <CSPProvider disableStyleElements>
        <KumoLocaleProvider translations={{ label: { optional: "facultatif", tooltip: "Aide" } }}>
          <TooltipProvider>
            <Entree duLien={duLien} />
          </TooltipProvider>
        </KumoLocaleProvider>
      </CSPProvider>
    </StrictMode>,
  );
