import { emit } from "@tauri-apps/api/event";
import type { Instance } from "../../api";
import { mirrorBatch } from "./batchProgress";

export let instances: Instance[] = [];
export const setInstances = (next: Instance[]) => {
  instances = next;
};

export const instancesChanged = () => {
  void emit("instances://changed");
  mirrorBatch(instances);
};

export function endInstance(id: string, note: string) {
  const i = instances.find((x) => x.id === id);
  if (!i || i.state === "exited") return;
  i.state = "exited";
  i.endedAt = Date.now();
  i.note = note;
  instancesChanged();
}
