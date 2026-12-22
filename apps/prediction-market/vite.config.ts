import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig, loadEnv } from "vite";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { loadServerConfig } from "./server/config.ts";
import { createApiHandler, json } from "./server/http.ts";

const root = fileURLToPath(new URL(".", import.meta.url));
export default defineConfig(({ command, mode }) => ({
  base: process.env.APP_BASE_PATH || "/",
  // Public configuration is served at runtime; no environment values enter the bundle.
  envPrefix: [],
  plugins: [
    react(),
    tailwindcss(),
    {
      name: "market-api",
      configureServer(server) {
        if (command !== "serve" || mode === "test") return;
        const api = createApiHandler(
          loadServerConfig({ ...loadEnv(mode, root, ""), ...process.env }),
        );
        server.middlewares.use((request, response, next) => {
          void api(request, response)
            .then((handled) => {
              if (!handled) next();
            })
            .catch(() => json(response, 500, { error: "Server error." }));
        });
      },
    },
  ],
  server: {
    cors: false,
    headers: { "Content-Security-Policy": "frame-ancestors 'none'" },
  },
  resolve: { alias: { "@": path.resolve(root, "src") } },
}));
