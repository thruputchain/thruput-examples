/**
 * The page frame that every app shares: header, navigation, content width,
 * and page title. Every app keeps an identical copy of this file
 * (scripts/shared-files.test.mjs checks it), so all apps look the same.
 */
import { useId, useRef, useState, type ReactNode } from "react";
import { MenuIcon, XIcon } from "lucide-react";
import { cn } from "cn";
import { Button } from "@/components/ui/button";
import { Toaster } from "@/components/ui/sonner";

export function AppShell({
  product,
  homeHref = import.meta.env.BASE_URL,
  navigation,
  actions,
  banner,
  navigationKey,
  children,
}: {
  /** The app name after "Thruput", for example "Swap". */
  product: string;
  homeHref?: string;
  /** Links with the `app-nav-link` class. "Create ..." goes last. */
  navigation?: ReactNode;
  /** The wallet button, or another account action. */
  actions?: ReactNode;
  /** A notice above the header, for example the wallet install banner. */
  banner?: ReactNode;
  /** Changes on every navigation, such as the router's location key, to close the menu. */
  navigationKey?: string;
  children: ReactNode;
}) {
  return (
    <div className="isolate min-h-svh bg-background text-foreground">
      {banner}
      <AppHeader
        product={product}
        homeHref={homeHref}
        navigation={navigation}
        actions={actions}
        navigationKey={navigationKey}
      />
      <main className="mx-auto flex w-full max-w-6xl flex-col gap-8 px-4 py-10 sm:px-6 sm:py-14">
        {children}
      </main>
      <Toaster />
    </div>
  );
}

/** The title block at the top of every page. */
export function PageHeader({
  title,
  description,
  actions,
}: {
  title: ReactNode;
  description?: ReactNode;
  /** Buttons for this page, for example Refresh. */
  actions?: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-4">
      <div className="flex min-w-0 flex-col gap-2">
        <h1 className="app-page-title">{title}</h1>
        {description ? (
          <p className="text-muted-foreground">{description}</p>
        ) : null}
      </div>
      {actions ? (
        <div className="flex flex-wrap items-center gap-2">{actions}</div>
      ) : null}
    </div>
  );
}

function AppHeader({
  product,
  homeHref,
  navigation,
  actions,
  navigationKey,
}: {
  product: string;
  homeHref: string;
  navigation: ReactNode;
  actions: ReactNode;
  navigationKey: string | undefined;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  // Close the menu after any navigation, including the browser's Back button.
  const [menuLocation, setMenuLocation] = useState(navigationKey);
  if (menuLocation !== navigationKey) {
    setMenuLocation(navigationKey);
    setMenuOpen(false);
  }
  const navigationId = useId();
  const menuTrigger = useRef<HTMLButtonElement>(null);

  return (
    <header className="border-b bg-background">
      <div className="mx-auto flex min-h-20 max-w-6xl flex-wrap items-center gap-x-6 gap-y-2 px-4 py-3 sm:px-6 lg:min-h-22 lg:flex-nowrap">
        <a
          href={homeHref}
          aria-label={`Thruput ${product} homepage`}
          className="flex min-h-12 shrink-0 items-center gap-2 text-[17px] font-medium whitespace-nowrap min-[384px]:gap-3 min-[384px]:text-xl"
        >
          <picture className="shrink-0">
            <source
              srcSet={`${import.meta.env.BASE_URL}brand/stellar-dark.svg`}
              media="(prefers-color-scheme: dark)"
            />
            <img
              src={`${import.meta.env.BASE_URL}brand/stellar.svg`}
              width="100"
              height="25"
              alt="Stellar"
              className="w-20 min-[384px]:w-25"
            />
          </picture>
          <span className="border-l pl-2 min-[384px]:pl-3">
            Thruput {product}
          </span>
        </a>
        {navigation ? (
          <>
            <div className="flex flex-1 justify-end lg:hidden">
              <Button
                ref={menuTrigger}
                type="button"
                variant="ghost"
                size="icon"
                aria-label={menuOpen ? "Close navigation" : "Open navigation"}
                aria-expanded={menuOpen}
                aria-controls={navigationId}
                onClick={() => setMenuOpen(!menuOpen)}
              >
                {menuOpen ? (
                  <XIcon aria-hidden="true" />
                ) : (
                  <MenuIcon aria-hidden="true" />
                )}
              </Button>
            </div>
            <nav
              id={navigationId}
              aria-label="Main navigation"
              className={cn(
                "w-full flex-col gap-1 border-t pt-2 lg:flex lg:w-auto lg:flex-1 lg:flex-row lg:justify-end lg:border-0 lg:pt-0",
                menuOpen ? "flex" : "hidden",
              )}
              onClick={(event) => {
                if ((event.target as HTMLElement).closest("a"))
                  setMenuOpen(false);
              }}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  setMenuOpen(false);
                  menuTrigger.current?.focus();
                }
              }}
            >
              {navigation}
            </nav>
          </>
        ) : null}
        {actions ? (
          <div
            className={cn(
              "ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2",
              // On small screens, the actions go below the navigation menu.
              navigation &&
                "w-full border-t pt-2 lg:w-auto lg:border-0 lg:pt-0",
            )}
          >
            {actions}
          </div>
        ) : null}
      </div>
    </header>
  );
}
