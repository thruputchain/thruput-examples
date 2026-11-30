// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { toBase58 } from "@thruputchain/client";
import { toast } from "sonner";
import { CounterPage } from "../app";
import { initialSnapshot } from "../transactions/engine";
import { TopupSigner } from "./topup-signer";

vi.mock("sonner", () => ({
  // The page renders the toaster; these tests only check the toast calls.
  Toaster: () => null,
  toast: {
    loading: vi.fn(() => "topup-toast"),
    success: vi.fn(),
    error: vi.fn(),
    dismiss: vi.fn(),
  },
}));
beforeEach(() => vi.clearAllMocks());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("shows the current balance, prevents duplicate clicks, and updates one toast on success", async () => {
  let resolve!: (response: Response) => void;
  const fetchMock = vi.fn(
    () =>
      new Promise<Response>((done) => {
        resolve = done;
      }),
  );
  vi.stubGlobal("fetch", fetchMock);
  const { rerender } = render(<TopupSigner disabled={false} balance={0n} />);
  const button = screen.getByRole("button", {
    name: "Top up Signer (curr 0 native tokens)",
  }) as HTMLButtonElement;
  expect(button.disabled).toBe(false);
  fireEvent.click(button);
  fireEvent.click(button);
  expect(button.disabled).toBe(true);
  expect(button.getAttribute("aria-busy")).toBe("true");
  expect(fetchMock).toHaveBeenCalledTimes(1);
  expect(fetchMock).toHaveBeenCalledWith(
    "/api/topup",
    expect.objectContaining({ method: "POST", body: "{}" }),
  );
  expect(toast.loading).toHaveBeenCalledWith("Requesting signer airdrop…");
  resolve(
    Response.json({
      hash: toBase58(new Uint8Array(32).fill(0x44)),
      rawAmount: "100000000",
    }),
  );
  await waitFor(() =>
    expect(toast.success).toHaveBeenCalledWith(
      "Signer received 10 native tokens.",
      {
        id: "topup-toast",
      },
    ),
  );
  expect(button.disabled).toBe(false);
  rerender(<TopupSigner disabled={false} balance={100_000_000n} />);
  expect(
    screen.getByRole("button", {
      name: "Top up Signer (curr 10 native tokens)",
    }),
  ).toBe(button);
});

it("uses an error toast and permits a new attempt", async () => {
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(
        Response.json(
          { error: "Faucet cooldown. Try again later." },
          { status: 503 },
        ),
      )
      .mockResolvedValueOnce(
        Response.json({
          hash: toBase58(new Uint8Array(32).fill(0x44)),
          rawAmount: "10000001",
        }),
      ),
  );
  render(<TopupSigner disabled={false} balance={189_986_486n} />);
  const button = screen.getByRole("button", {
    name: "Top up Signer (curr 18.998 native tokens)",
  }) as HTMLButtonElement;
  fireEvent.click(button);
  await waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      "Faucet cooldown. Try again later.",
      { id: "topup-toast" },
    ),
  );
  expect(button.disabled).toBe(false);
  fireEvent.click(button);
  await waitFor(() =>
    expect(toast.success).toHaveBeenCalledWith(
      "Signer received 1.0000001 native tokens.",
      { id: "topup-toast" },
    ),
  );
});

it("hides development top-ups when that signer is unavailable or inactive", () => {
  const fetchMock = vi.fn();
  vi.stubGlobal("fetch", fetchMock);
  render(
    <CounterPage config={null} snapshot={initialSnapshot} send={vi.fn()} />,
  );
  const button = screen.queryByRole("button", {
    name: /^Top up Signer/,
  });
  expect(button).toBeNull();
  expect(fetchMock).not.toHaveBeenCalled();
});
