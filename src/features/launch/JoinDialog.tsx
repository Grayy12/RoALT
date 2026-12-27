import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type AccountSummary, type JoinCandidate, type PresenceKind } from "../../api";
import { qk } from "../../data";
import { t } from "../../i18n";
import { Dialog } from "../../ui/Dialog";
import { Input } from "../../ui/Field";
import { riseIn, STAGGER } from "../../ui/motion";
import { accountName, Avatar, PresenceStatus } from "../accounts/shared";
import { ListFailed, ListLoading } from "./listStates";
import "./launch.css";

const RANK: Record<PresenceKind, number> = { inGame: 0, studio: 1, online: 2, unknown: 3, offline: 4 };

export function JoinDialog({
  open,
  onClose,
  account,
  accounts,
  onPick,
}: {
  open: boolean;
  onClose: () => void;
  account: AccountSummary | null;
  accounts: AccountSummary[];
  onPick: (c: JoinCandidate) => void;
}) {
  const id = account?.id ?? 0;
  const list = useQuery({
    queryKey: [...qk.join, id],
    queryFn: () => api.joinCandidates(id),
    enabled: open && account !== null,
    staleTime: 0,
  });
  const [q, setQ] = useState("");
  useEffect(() => {
    if (open) setQ("");
  }, [open]);

  const needle = q.trim().toLowerCase();
  const ready = !!list.data && !list.isFetching;
  const shown = (list.data ?? [])
    .filter((c) => !needle || `${c.displayName}\n${c.username}`.toLowerCase().includes(needle))
    .sort((a, b) => RANK[a.presence.kind] - RANK[b.presence.kind]);

  const rows = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const els = rows.current?.children;
    if (ready && els && els.length <= STAGGER.listLimit) [...els].forEach((el, i) => riseIn(el, i));
  }, [ready, list.dataUpdatedAt]);

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={account ? t("launch.join.titleAs", { name: accountName(account) }) : t("launch.joinSomeone")}
      width={480}
    >
      <div className="px-[22px] pb-3">
        <Input
          leading="search"
          aria-label={t("launch.join.filterPeople")}
          placeholder={t("launch.join.filterByName")}
          autoComplete="off"
          disabled={!account}
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </div>
      <div className="scroll max-h-[min(420px,60vh)] px-3 pb-2">
        {!account ? (
          <p className="px-2.5 py-4 text-fg-2">{t("servers.noValidAccount")}</p>
        ) : list.isError ? (
          <ListFailed list={list} inset="px-2.5" />
        ) : !ready ? (
          <ListLoading radius={999} inset="px-2.5" />
        ) : shown.length === 0 ? (
          <p className="px-2.5 py-4 text-fg-2">{needle ? t("launch.join.nobodyMatches") : t("launch.join.nobody")}</p>
        ) : (
          <div ref={rows} className="flex flex-col">
            {shown.map((c) => (
              <Row key={c.userId} c={c} account={accounts.find((a) => a.id === c.accountId)} onPick={() => onPick(c)} />
            ))}
          </div>
        )}
      </div>
      <p className="meta px-[22px] py-3 border-t border-line text-pretty">{t("launch.join.footer")}</p>
    </Dialog>
  );
}

function Row({ c, account, onPick }: { c: JoinCandidate; account?: AccountSummary; onPick: () => void }) {
  return (
    <button type="button" className="launch-person" onClick={onPick}>
      {account ? (
        <Avatar account={account} size={28} />
      ) : (
        <span aria-hidden="true" className="launch-initials">
          {c.displayName
            .replace(/[^\p{L}\p{N}]/gu, "")
            .slice(0, 2)
            .toUpperCase() || "?"}
        </span>
      )}
      <span className="flex flex-col min-w-0 flex-1 leading-tight">
        <span className="font-semibold truncate">{c.displayName}</span>
        <span className="mono text-xs text-fg-3 truncate">@{c.username}</span>
      </span>
      {account && <span className="tag">{t("launch.join.yourAccount")}</span>}
      <span className="flex justify-end min-w-0 max-w-[40%] text-xs">
        <PresenceStatus presence={c.presence} />
      </span>
    </button>
  );
}
