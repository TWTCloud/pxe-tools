/// <reference types="vitest/config" />
import { resolve } from "node:path"
import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import { defineConfig, loadEnv } from "vite"

export default defineConfig(({ mode }) => {
  // VITE_DEMO=1 remplace la source de données par celle de la maquette. L'alias, et non un test dans le code,
  // garantit que rien de la démonstration n'entre dans une construction publiée ; elle part dans un autre dossier.
  const demo = loadEnv(mode, import.meta.dirname, "VITE_").VITE_DEMO === "1"
  return {
    base: "/app/",
    plugins: [react(), tailwindcss()],
    resolve: {
      alias: [
        { find: "@donnees", replacement: resolve(import.meta.dirname, demo ? "src/demo/source.tsx" : "src/api/serveur.ts") },
        // L'indicateur de chargement de Kumo heurte la politique de contenu sous Firefox : voir src/indicateur.tsx.
        { find: /^\.{1,2}\/(?:chunks\/)?loader-[a-z0-9]+\.js$/, replacement: resolve(import.meta.dirname, "src/indicateur.tsx") },
      ],
    },
    // La politique de contenu du serveur refuse tout ce qui est écrit dans la page : aucune ressource en `data:`.
    build: {
      assetsInlineLimit: 0,
      outDir: demo ? "dist-demo" : "dist",
      // `entree.html` : les écrans d’avant la session. La démonstration n’a pas de serveur à qui parler.
      rolldownOptions: { input: demo ? ["index.html"] : ["index.html", "entree.html"] },
    },
    test: { environment: "node" },
  }
})
