import type { ClientMetrics, Instance } from "../../api";

export type Col =
  "cpu" | "memory" | "commit" | "gpu" | "gpuMem" | "fps" | "fpsLow" | "read" | "write" | "up" | "restarts";
export type Sort = { col: Col; dir: "desc" | "asc" } | null;

const SORT_BY: Record<Col, (i: Instance, m?: ClientMetrics) => number | null | undefined> = {
  cpu: (_, m) => m?.cpuPct,
  memory: (_, m) => m?.memoryMb,
  commit: (_, m) => m?.privateMb,
  gpu: (_, m) => m?.gpuPct,
  gpuMem: (_, m) => m?.gpuMemMb,
  fps: (_, m) => m?.fps,
  fpsLow: (_, m) => m?.fpsLow,
  read: (_, m) => m?.readBps,
  write: (_, m) => m?.writeBps,
  up: (i) => -i.startedAt,
  restarts: (i) => i.rejoins,
};

export const nextSort = (s: Sort, col: Col): Sort =>
  !s || s.col !== col ? { col, dir: "desc" } : s.dir === "desc" ? { col, dir: "asc" } : null;

export function sortRows(list: Instance[], by: Sort, metrics: Map<string, ClientMetrics>) {
  if (!by) return list;
  const key = (i: Instance) => SORT_BY[by.col](i, metrics.get(i.id)) ?? null;
  const dir = by.dir === "desc" ? -1 : 1;
  return [...list].sort((a, b) => {
    const [x, y] = [key(a), key(b)];
    return x === null || y === null ? Number(x === null) - Number(y === null) : (x - y) * dir;
  });
}

export function keepOrder(list: Instance[], ids: string[]) {
  const at = new Map(ids.map((id, n) => [id, n]));
  return [...list].sort((a, b) => (at.get(a.id) ?? ids.length) - (at.get(b.id) ?? ids.length));
}
