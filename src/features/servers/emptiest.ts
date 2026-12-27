import { useEffect, useRef, useState } from "react";
import { api, type LaunchTarget } from "../../api";
import { toastError } from "../../ui/Toast";

export function useEmptiest(placeId: number | null, accountIds: number[]) {
  const asked = `${placeId}:${accountIds.join()}`;
  const [finding, setFinding] = useState(false);
  const search = useRef(0);
  const latest = useRef(asked);
  latest.current = asked;
  const shown = useRef(asked);
  const cancel = () => {
    search.current = 0;
    setFinding(false);
  };
  useEffect(() => {
    if (shown.current === asked) return;
    shown.current = asked;
    cancel();
  }, [asked]);

  const find = async (onFound: (target: LaunchTarget) => void) => {
    if (search.current || placeId === null) return;
    const mine = (search.current = performance.now());
    const wanted = () => search.current === mine && latest.current === asked;
    setFinding(true);
    try {
      const server = await api.serversEmptiest(placeId, accountIds);
      if (wanted()) onFound({ kind: "server", placeId, jobId: server.id });
    } catch (e) {
      if (wanted()) toastError(e);
    } finally {
      if (search.current === mine) cancel();
    }
  };
  return { finding, find, cancel };
}
