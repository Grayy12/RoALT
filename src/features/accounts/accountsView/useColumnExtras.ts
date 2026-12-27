import { useMemo } from "react";
import { useQueries, useQuery } from "@tanstack/react-query";
import { api, type AccountSummary } from "../../../api";
import { accountValueQuery } from "../../../data";
import type { Col, Extra } from "../columns";

export function useColumnExtras(accounts: AccountSummary[], has: (c: Col) => boolean): Extra {
  const playtime = useQuery({
    queryKey: ["playtime"],
    queryFn: api.playtimeList,
    enabled: has("playtime"),
    staleTime: 60_000,
  }).data;
  const robux = useQuery({
    queryKey: ["accountsRobux"],
    queryFn: api.accountsRobux,
    enabled: has("robux"),
    staleTime: 60_000,
  }).data;
  const values = useQueries({ queries: has("rap") ? accounts.map((a) => accountValueQuery(a.id)) : [] });
  const rapKey = values.map((v) => v.dataUpdatedAt).join(",");
  return useMemo(() => {
    const pt = new Map<number, number>();
    for (const r of playtime ?? []) pt.set(r.accountId, (pt.get(r.accountId) ?? 0) + r.ms);
    return {
      playtime: pt,
      robux: new Map(robux ?? []),
      rap: new Map(values.flatMap((v, i) => (v.data ? [[accounts[i]!.id, v.data.rap] as const] : []))),
    };
  }, [playtime, robux, rapKey, accounts]);
}
