import type { ReactNode } from "react";
import { NavLink, useLocation } from "react-router-dom";
import { useWallet } from "@thruputchain/react";
import { AppShell } from "@/components/app-shell";
import {
  WalletControls,
  WalletInstallBanner,
} from "@/components/wallet-controls";

export function AppLayout({ children }: { children: ReactNode }) {
  const location = useLocation();
  const wallet = useWallet();
  return (
    <AppShell
      navigationKey={location.key}
      product="Markets"
      banner={<WalletInstallBanner />}
      navigation={
        <>
          <NavLink className="app-nav-link" to="/markets" end>
            Markets
          </NavLink>
          {wallet.status === "connected" ? (
            <NavLink className="app-nav-link" to="/markets/new">
              Create market
            </NavLink>
          ) : (
            <button
              type="button"
              disabled
              className="app-nav-link pointer-events-none opacity-50"
            >
              Create market
            </button>
          )}
        </>
      }
      actions={<WalletControls />}
    >
      {children}
    </AppShell>
  );
}
