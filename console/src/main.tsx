import { source } from "@donnees";
import { KumoLocaleProvider, Toasty, TooltipProvider } from "@cloudflare/kumo";
// Kumo embarque sa propre copie de Base UI : seul son CSPProvider partage le même contexte.
import { CSPProvider } from "@cloudflare/kumo/primitives/csp-provider";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app.tsx";
import { messages } from "./messages.ts";
import { analyser } from "./route.ts";
import { appliquerTheme, themeAffiche } from "./theme.ts";
import "./theme.css";

source.demarrer();
appliquerTheme(themeAffiche(analyser(window.location.hash).parametres));

const racine = document.getElementById("root");
if (racine)
  createRoot(racine).render(
    <StrictMode>
      {/* La politique de contenu refuse tout élément <style> écrit par la page : sa règle est dans theme.css. */}
      <CSPProvider disableStyleElements>
        <KumoLocaleProvider translations={{ layerDialog: { close: "Fermer", cancel: "Annuler" }, breadcrumbs: { label: "Fil d’Ariane", copy: "Copier", copyTooltip: "Copier" }, label: { optional: "facultatif", tooltip: "Aide" } }}>
          <TooltipProvider>
            <Toasty toastManager={messages}>
              <App />
            </Toasty>
          </TooltipProvider>
        </KumoLocaleProvider>
      </CSPProvider>
    </StrictMode>,
  );
