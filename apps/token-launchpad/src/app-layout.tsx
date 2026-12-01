import type { ReactNode } from "react";
import { NavLink, useLocation } from "react-router-dom";
import { AppShell } from "@/components/app-shell";
import {
  WalletControls,
  WalletInstallBanner,
} from "@/components/wallet-controls";

export function AppLayout({ children }: { children: ReactNode }) {
  const location = useLocation();
  return (
    <AppShell
      navigationKey={location.key}
      product="Launchpad"
      banner={<WalletInstallBanner />}
      navigation={
        <>
          <NavLink className="app-nav-link" to="/tokens">
            Tokens
          </NavLink>
          <NavLink className="app-nav-link" to="/my-tokens">
            My tokens
          </NavLink>
          <NavLink className="app-nav-link" to="/create">
            Create token
          </NavLink>
        </>
      }
      actions={<WalletControls />}
    >
      {children}
    </AppShell>
  );
}
