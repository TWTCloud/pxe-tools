import { resolve } from "node:path"
import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import { defineConfig } from "vite"
import { viteSingleFile } from "vite-plugin-singlefile"

// Un fichier HTML autonome par version : PAGE=maquette.
const page = process.env.PAGE ?? "maquette"

export default defineConfig({
  plugins: [react(), tailwindcss(), viteSingleFile()],
  build: {
    emptyOutDir: false,
    rollupOptions: { input: resolve(import.meta.dirname, `${page}.html`) },
  },
})
