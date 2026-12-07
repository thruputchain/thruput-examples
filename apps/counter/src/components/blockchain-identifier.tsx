import { ArrowUpRightIcon } from "lucide-react";

export function BlockchainIdentifier({
  value,
  kind,
  explorerUrl,
}: {
  value: string;
  kind: "tx" | "address";
  explorerUrl: string | null;
}) {
  const short = `${value.slice(0, 8)}…${value.slice(-4)}`;
  return explorerUrl ? (
    <a
      href={`${explorerUrl}/${kind}/${value}`}
      target="_blank"
      rel="noopener noreferrer"
      title={value}
      aria-label={`${kind === "tx" ? "Transaction" : "Contract"} ${value} (opens in new tab)`}
      className="inline-flex items-center gap-1 font-mono underline decoration-dotted underline-offset-4 hover:text-foreground"
    >
      {short}
      <ArrowUpRightIcon aria-hidden="true" className="size-3.5" />
    </a>
  ) : (
    <span title={value} className="font-mono">
      {short}
    </span>
  );
}
