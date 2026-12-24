import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

/*
 * Builds the test page of the parts of Chats. The app's own build never sees it. To look at it by
 * hand: `pnpm --dir web exec vite --config e2e/bots/vite.config.ts`, then open /e2e/bots/?scene=list.
 */
export default defineConfig({
  root: fileURLToPath(new URL("../..", import.meta.url)),
  plugins: [react(), tailwindcss()],
  define: { __ZEROHEAD_HOSTED__: "true" },
  build: { rollupOptions: { input: fileURLToPath(new URL("index.html", import.meta.url)) } },
  server: { fs: { allow: [fileURLToPath(new URL("../../..", import.meta.url))] } },
});
