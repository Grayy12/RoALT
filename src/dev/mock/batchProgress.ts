import { emit } from "@tauri-apps/api/event";
import type { BulkProgress, BulkStage, Instance } from "../../api";
import { find } from "./accounts";

export let batch: BulkProgress | null = null;
export const setBatch = (next: BulkProgress) => {
  batch = next;
};

export let batchCancel = false;
export const setBatchCancel = (next: boolean) => {
  batchCancel = next;
};

export function bulkChanged() {
  if (batch) void emit("bulk://progress", structuredClone(batch));
}
export function mirrorBatch(instances: Instance[]) {
  if (!batch || batch.done) return;
  let moved = false;
  for (const item of batch.items) {
    const i = instances.find((x) => x.id === item.instanceId);
    if (!i || item.stage.kind === "failed" || item.stage.kind === "cancelled") continue;
    const stage: BulkStage =
      i.state === "disconnected" && find(i.accountId)?.allowDisconnect
        ? { kind: "done" }
        : i.state === "disconnected" || i.state === "exited"
          ? { kind: "failed", message: i.note ?? (i.state === "exited" ? "Closed" : "Disconnected") }
          : { kind: i.state };
    if (stage.kind !== item.stage.kind) {
      item.stage = stage;
      moved = true;
    }
  }
  if (moved) bulkChanged();
}
