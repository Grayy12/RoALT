import { useEffect, useMemo, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, type AccountSummary } from "../../../api";
import { qk, setAccounts } from "../../../data";

export function useAccountOrder(accounts: AccountSummary[], byId: Map<number, AccountSummary>) {
  const qc = useQueryClient();
  const [order, setOrder] = useState<number[] | null>(null);
  useEffect(() => setOrder(null), [accounts]);
  const ordered = useMemo(
    () => (order ? order.flatMap((id) => byId.get(id) ?? []) : accounts),
    [order, byId, accounts],
  );
  const reorder = useMutation({
    mutationFn: (ids: number[]) => api.accountsReorder(ids),
    onError: () => qc.invalidateQueries({ queryKey: qk.accounts }),
  });
  const applyOrder = (ids: number[]) => {
    setOrder(ids);
    setAccounts(qc, (list) => list.map((a) => ({ ...a, sortOrder: ids.indexOf(a.id) })));
    reorder.mutate(ids);
  };
  return { ordered, applyOrder };
}
