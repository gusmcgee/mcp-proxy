import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [tailwindcss()],
  // The page's security policy only allows files.
  build: { assetsInlineLimit: 0 },
});
