import type { AccountSummary, AccountValue, LimitedItem, RolimonsItem } from "../../api";
import { settings } from "./settings";

export const LIMITEDS: [assetId: number, name: string, rap: number][] = [
  [1029025, "The Classic ROBLOX Fedora", 431_023],
  [1365767, "Valkyrie Helm", 263_297],
  [1031429, "Domino Crown", 6_120_000],
  [20573078, "Shaggy", 1_438],
  [1125510, "The Void Star", 980_000],
  [19027209, "Perfectly Legitimate Business Hat", 42_100],
  [48474313, "Red Sparkle Time Fedora", 395_000],
  [1158416, "Sparkle Time Fedora", 22_500],
  [16630147, "Bluesteel Bathysphere", 7_800],
  [1081300, "Subspace Tripmine", 1_250],
  [4390891467, "Korblox Deathspeaker", 15_400],
  [11748356, "Clockwork's Headphones", 52_300],
];
const ROLI_SAYS: Record<number, Omit<RolimonsItem, "name" | "rap">> = {
  1029025: { value: 450_000, demand: 4, trend: 2, projected: false, hyped: false, rare: true, acronym: "CF" },
  1365767: { value: null, demand: 2, trend: 1, projected: true, hyped: false, rare: false, acronym: "Valk" },
  1031429: { value: 6_500_000, demand: 3, trend: 3, projected: false, hyped: true, rare: true, acronym: "DC" },
  1125510: { value: 1_100_000, demand: 1, trend: 0, projected: false, hyped: false, rare: false, acronym: null },
};
export const ROLI: Record<number, RolimonsItem> = Object.fromEntries(
  LIMITEDS.map(([id, name, rap]) => [
    id,
    {
      name,
      rap,
      ...(ROLI_SAYS[id] ?? {
        value: null,
        demand: null,
        trend: null,
        projected: false,
        hyped: false,
        rare: false,
        acronym: null,
      }),
    },
  ]),
);
export const holdings = new Map<
  number,
  { fetchedAt: number; items: { assetId: number; name: string; copies: number; rap: number }[] }
>();
export function holdingsOf(a: AccountSummary) {
  const picked = a.id === 1 ? LIMITEDS : a.alias === "Trader" ? [] : LIMITEDS.filter((_, i) => (i + a.id) % 4 === 0);
  return picked.map(([assetId, name, rap], i) => ({ assetId, name, rap, copies: a.id === 1 && i < 2 ? 2 : 1 }));
}
export function valueOf(h: {
  fetchedAt: number;
  items: { assetId: number; name: string; copies: number; rap: number }[];
}): AccountValue {
  const roli = settings.rolimonsValues;
  const items: LimitedItem[] = h.items.map((i) => ({ ...i, rolimons: roli ? (ROLI[i.assetId] ?? null) : null }));
  const worth = (i: LimitedItem) => i.rolimons?.value ?? i.rap;
  const top = [...items].sort((x, y) => worth(y) - worth(x)).slice(0, 10);
  return {
    count: items.reduce((n, i) => n + i.copies, 0),
    rap: items.reduce((n, i) => n + i.rap * i.copies, 0),
    value: roli ? items.reduce((n, i) => n + worth(i) * i.copies, 0) : null,
    top,
    partial: false,
    fetchedAt: h.fetchedAt,
  };
}
