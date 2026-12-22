import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "@/app";
import { loadRuntimeConfig } from "@/config";
import { createReadClient } from "@/thruput/client";
import { AppShell, PageHeader } from "@/components/app-shell";
import { Button } from "@/components/ui/button";
import "@/styles.css";

const root = createRoot(document.getElementById("root")!);
async function start() {
  root.render(
    <AppShell product="Markets">
      <p role="status" className="text-muted-foreground">
        Loading application configuration…
      </p>
    </AppShell>,
  );
  try {
    const config = await loadRuntimeConfig();
    const client = await createReadClient(config);
    root.render(
      <StrictMode>
        <App config={config} client={client} />
      </StrictMode>,
    );
  } catch (error) {
    root.render(
      <AppShell product="Markets">
        <PageHeader
          title="Prediction markets could not start"
          actions={<Button onClick={() => void start()}>Try again</Button>}
        />
        <p role="alert" className="text-destructive">
          {error instanceof Error ? error.message : "Could not start the app"}
        </p>
      </AppShell>,
    );
  }
}
void start();
