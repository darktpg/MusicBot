import { resolve } from "node:path"
import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import { defineConfig } from "vite"
import { viteSingleFile } from "vite-plugin-singlefile"

// Baut das Dashboard als EINE index.html nach ../static/ – die Rust-Binary bettet sie per include_str! ein.
export default defineConfig({
  plugins: [react(), tailwindcss(), viteSingleFile()],
  resolve: {
    alias: {
      "@": resolve(import.meta.dirname, "./src"),
    },
  },
  build: {
    outDir: "../static",
    emptyOutDir: false,
  },
  server: {
    // npm run dev: API an den laufenden Bot weiterreichen
    proxy: { "/api": "http://127.0.0.1:8099" },
  },
})
