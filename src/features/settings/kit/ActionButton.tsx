import { Button } from "../../../ui/Button";
import { Morph, Swap } from "../../../ui/motion";

export function ActionButton({
  busy,
  label,
  busyLabel,
  onRun,
  describedBy,
}: {
  busy: boolean;
  label: string;
  busyLabel: string;
  onRun: () => void;
  describedBy?: string;
}) {
  return (
    <Morph>
      <Button size="md" busy={busy} aria-describedby={describedBy} onClick={() => !busy && onRun()}>
        <Swap k={busy ? "busy" : "idle"}>{busy ? busyLabel : label}</Swap>
      </Button>
    </Morph>
  );
}
