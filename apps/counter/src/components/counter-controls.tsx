import { MinusIcon, PlusIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { Direction } from "../transactions/engine";

export function CounterControls({
  disabled,
  value,
  send,
}: {
  disabled: boolean;
  value: bigint | null;
  send(direction: Direction): void;
}) {
  return (
    <div className="grid grid-cols-2 gap-3">
      <Button
        type="button"
        variant="outline"
        disabled={disabled || value === 0n}
        onClick={() => send("decrement")}
      >
        <MinusIcon data-icon="inline-start" aria-hidden="true" />
        Decrement
      </Button>
      <Button
        type="button"
        disabled={disabled}
        onClick={() => send("increment")}
      >
        <PlusIcon data-icon="inline-start" aria-hidden="true" />
        Increment
      </Button>
    </div>
  );
}
