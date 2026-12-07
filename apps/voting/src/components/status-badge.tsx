import { Badge } from "@/components/ui/badge";
import { statusName, type Poll } from "../contracts/polls";

/** Draft, Open, or Closed. Only an open poll uses the primary color. */
export function StatusBadge({ status }: { status: Poll["status"] }) {
  const name = statusName(status);
  return (
    <Badge
      variant={
        name === "Open" ? "default" : name === "Draft" ? "secondary" : "outline"
      }
    >
      {name}
    </Badge>
  );
}
