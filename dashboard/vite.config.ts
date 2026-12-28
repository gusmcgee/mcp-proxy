import tailwindcss from "@tailwindcss/vite";
import { tanstackRouter } from "@tanstack/router-plugin/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  // The router has to come before React.
  plugins: [tanstackRouter({ target: "react" }), react(), tailwindcss()],
  // The page's security policy only allows files.
  build: { assetsInlineLimit: 0 },
});
