import { useMemo } from "react";
import { useInstances } from "../../../data";
import { isLive } from "../Running";

export function useLive() {
  const instances = useInstances().data;
  return useMemo(() => new Set((instances ?? []).filter(isLive).map((i) => i.accountId)), [instances]);
}
