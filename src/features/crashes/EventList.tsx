import { useState, type ReactNode } from "react";
import { useQueryClient, type UseQueryResult } from "@tanstack/react-query";

import type { AccountSummary } from "../../api";
import { useAccounts } from "../../data";
import { t, type Key } from "../../i18n";
import { Skeleton } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { Select } from "../../ui/Field";
import { accountName } from "../accounts/shared";
import { Problem } from "../browse/Native";
import { exportCsv } from "./exportCsv";

type Event<K> = { id: number; accountId: number | null; kind: K };

export function EventList<K extends string, E extends Event<K>>({
  events,
  queryKey,
  lead,
  empty,
  csv,
  kinds,
  page,
  className,
  row,
}: {
  events: UseQueryResult<E[]>;
  queryKey: readonly string[];
  lead: Key;
  empty: Key;
  csv: { name: string; hint: Key; export: Parameters<typeof exportCsv>[1] };
  kinds: (all: E[]) => { value: K; label: string }[];
  page: number;
  className: string;
  row: (event: E, account: AccountSummary | undefined) => ReactNode;
}) {
  const qc = useQueryClient();
  const accounts = useAccounts().data ?? [];
  const [only, setOnly] = useState("");
  const [kind, setKind] = useState("");
  const [shown, setShown] = useState(page);

  const byId = new Map(accounts.map((a) => [a.id, a]));
  const all = events.data ?? [];
  const had = accounts.filter((a) => all.some((e) => e.accountId === a.id));
  const picked = had.some((a) => String(a.id) === only) ? only : "";
  const rows = all.filter((e) => (!picked || String(e.accountId) === picked) && (!kind || e.kind === kind));
  const pick = (set: (v: string) => void) => (v: string) => {
    set(v);
    setShown(page);
  };

  return (
    <>
      <header className="crashes-head">
        <div className="crashes-bar">
          <p className="page-sub flex-1 min-w-0">{t(lead)}</p>
          <span className="flex flex-wrap gap-2">
            {all.length > 0 && (
              <Button icon="download" data-tip={t(csv.hint)} onClick={() => void exportCsv(csv.name, csv.export)}>
                {t("common.exportCsv")}
              </Button>
            )}
            <Button icon="refresh" busy={events.isFetching} onClick={() => void qc.invalidateQueries({ queryKey })}>
              {t("ui.refresh")}
            </Button>
          </span>
        </div>
        {all.length > 0 && (
          <div className="crashes-bar">
            <Select
              aria-label={t("crashes.kind")}
              className="crashes-select"
              value={kind}
              onChange={pick(setKind)}
              options={[{ value: "", label: t("crashes.allKinds") }, ...kinds(all)]}
            />
            {had.length > 1 && (
              <Select
                aria-label={t("monitor.account")}
                className="crashes-select"
                value={picked}
                onChange={pick(setOnly)}
                options={[
                  { value: "", label: t("common.allAccounts") },
                  ...had.map((a) => ({ value: String(a.id), label: accountName(a) })),
                ]}
              />
            )}
          </div>
        )}
      </header>

      {events.error ? (
        <Problem error={events.error} onRetry={() => void events.refetch()} />
      ) : !events.data ? (
        <Skeleton width="100%" height={180} />
      ) : rows.length === 0 ? (
        <div className="empty">
          <p className="font-semibold text-fg">{t("crashes.emptyTitle")}</p>
          <p>{t(all.length ? "crashes.emptyFiltered" : empty)}</p>
        </div>
      ) : (
        <ul className={className}>
          {rows.slice(0, shown).map((e) => row(e, e.accountId === null ? undefined : byId.get(e.accountId)))}
        </ul>
      )}
      {rows.length > shown && (
        <Button size="md" variant="ghost" className="self-start mt-3" onClick={() => setShown((n) => n + page)}>
          {t("market.more", { shown, total: rows.length })}
        </Button>
      )}
    </>
  );
}
