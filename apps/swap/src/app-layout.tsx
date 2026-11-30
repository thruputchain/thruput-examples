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
      product="Swap"
      banner={<WalletInstallBanner />}
      navigation={
        <>
          <NavLink className="app-nav-link" to="/pools" end>
            Pools
          </NavLink>
          <NavLink className="app-nav-link" to="/pools/new">
            Create pool
          </NavLink>
        </>
      }
      actions={<WalletControls />}
    >
      {children}
    </AppShell>
  );
}
