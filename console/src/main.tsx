import { source } from "@donnees";
import { KumoLocaleProvider, Toasty, TooltipProvider } from "@cloudflare/kumo";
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
      <KumoLocaleProvider translations={{ layerDialog: { close: "Fermer", cancel: "Annuler" }, breadcrumbs: { label: "Fil d’Ariane", copy: "Copier", copyTooltip: "Copier" }, label: { optional: "facultatif", tooltip: "Aide" } }}>
        <TooltipProvider>
          <Toasty toastManager={messages}>
            <App />
          </Toasty>
        </TooltipProvider>
      </KumoLocaleProvider>
    </StrictMode>,
  );
