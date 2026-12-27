import type { RemotePage, RemoteSnapshot } from "../types";
import type { PcRuntime } from "./pcRuntime";
import { LIST_TOO_LONG } from "./problemTexts";

const MAX_LIST_ITEMS = 10_000;

export type ListName = RemotePage["list"] | "accounts";
export const ALL_LISTS: ListName[] = [
  "accounts",
  "groups",
  "favourites",
  "instances",
  "metrics",
  "crashes",
  "bulkItems",
];

export function appendPage<T>(rt: PcRuntime, list: T[], offset: number, items: T[]): T[] | null {
  const cut = () => (rt.lastNotice = { error: true, message: LIST_TOO_LONG, at: Date.now() });
  if (list.length >= MAX_LIST_ITEMS && offset >= MAX_LIST_ITEMS) {
    cut();
    return list;
  }
  if (offset !== list.length) return null;
  if (list.length + items.length > MAX_LIST_ITEMS) {
    cut();
    return [...list, ...items.slice(0, MAX_LIST_ITEMS - list.length)];
  }
  return [...list, ...items];
}

export function withPage(rt: PcRuntime, snap: RemoteSnapshot, offset: number, page: RemotePage): RemoteSnapshot | null {
  switch (page.list) {
    case "groups": {
      const groups = appendPage(rt, snap.groups, offset, page.items);
      return groups && { ...snap, groups };
    }
    case "favourites": {
      const favourites = appendPage(rt, snap.favourites, offset, page.items);
      return favourites && { ...snap, favourites };
    }
    case "instances": {
      const instances = appendPage(rt, snap.instances, offset, page.items);
      return instances && { ...snap, instances };
    }
    case "metrics": {
      const metrics = appendPage(rt, snap.metrics, offset, page.items);
      return metrics && { ...snap, metrics };
    }
    case "crashes": {
      const crashes = appendPage(rt, snap.crashes, offset, page.items);
      return crashes && { ...snap, crashes };
    }
    case "bulkItems": {
      const bulk = snap.bulkProgress;
      const items = bulk && appendPage(rt, bulk.items, offset, page.items);
      return bulk && items && { ...snap, bulkProgress: { ...bulk, items } };
    }
  }
}
