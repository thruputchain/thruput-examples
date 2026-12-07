import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom has no media queries; the toaster reads the system color scheme.
if (typeof window !== "undefined")
  window.matchMedia ??= (query: string) =>
    ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent: () => false,
    }) satisfies MediaQueryList;

const localValues = new Map<string, string>();
const defaultLocks = {
  request: async (
    name: string,
    options: LockOptions,
    callback: (lock: Lock) => Promise<unknown>,
  ) => callback({ name, mode: options.mode ?? "exclusive" }),
};
if (typeof window !== "undefined") {
  Object.defineProperty(window, "localStorage", {
    configurable: true,
    value: {
      get length() {
        return localValues.size;
      },
      clear: () => localValues.clear(),
      getItem: (key: string) => localValues.get(key) ?? null,
      key: (index: number) => [...localValues.keys()][index] ?? null,
      removeItem: (key: string) => localValues.delete(key),
      setItem: (key: string, value: string) => localValues.set(key, String(value)),
    } satisfies Storage,
  });

  Object.defineProperty(window.navigator, "locks", {
    configurable: true,
    value: defaultLocks,
  });
}

afterEach(() => {
  cleanup();
  if (typeof window !== "undefined") {
    Object.defineProperty(window.navigator, "locks", {
      configurable: true,
      value: defaultLocks,
    });
  }
});
