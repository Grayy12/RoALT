import type { UseQueryResult } from "@tanstack/react-query";
import { asError } from "../../api";
import { t } from "../../i18n";
import { Skeleton } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { friendly } from "../../ui/Toast";

export function ListFailed({ list, inset = "" }: { list: UseQueryResult<unknown>; inset?: string }) {
  return (
    <div className={`flex flex-col items-start gap-3 py-4 ${inset}`}>
      <p role="alert" className="alert">
        {friendly(asError(list.error))}
      </p>
      <Button
        size="md"
        icon="refresh"
        busy={list.isFetching}
        disabled={list.isFetching}
        onClick={() => void list.refetch()}
      >
        {t("common.tryAgain")}
      </Button>
    </div>
  );
}

export function ListLoading({ radius, inset = "" }: { radius: number; inset?: string }) {
  return (
    <div aria-busy="true" aria-label={t("common.loading")}>
      {[160, 120, 140].map((w) => (
        <div key={w} className={`flex items-center gap-3 min-h-[52px] ${inset}`}>
          <Skeleton width={28} height={28} radius={radius} />
          <div className="flex flex-col gap-1.5">
            <Skeleton width={w} height={12} />
            <Skeleton width={w * 0.6} height={10} />
          </div>
        </div>
      ))}
    </div>
  );
}
