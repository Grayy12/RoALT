import type { UseInfiniteQueryResult } from "@tanstack/react-query";
import { asError } from "../../../api";
import { t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { friendly } from "../../../ui/Toast";

export function ListEnd({
  list,
  empty,
  emptyText,
  locked,
  pageSize,
  onRefresh,
}: {
  list: UseInfiniteQueryResult<unknown>;
  empty: boolean;
  emptyText: string;
  locked: boolean;
  pageSize: number;
  onRefresh: () => void;
}) {
  return (
    <div className="flex flex-col items-center gap-3 p-4 text-center text-fg-2 empty:hidden">
      {list.isError ? (
        <>
          <p role="alert" className="alert text-start">
            {friendly(asError(list.error))}
          </p>
          <Button
            size="md"
            icon="refresh"
            busy={list.isFetching}
            aria-disabled={list.isFetching || undefined}
            disabled={locked}
            onClick={() => !list.isFetching && void (list.isFetchNextPageError ? list.fetchNextPage() : onRefresh())}
          >
            {t("common.tryAgain")}
          </Button>
        </>
      ) : list.isSuccess && empty ? (
        <p>{emptyText}</p>
      ) : (
        list.hasNextPage && (
          <Button
            size="md"
            busy={list.isFetchingNextPage}
            aria-disabled={list.isFetching || undefined}
            disabled={locked}
            onClick={() => !list.isFetching && void list.fetchNextPage()}
          >
            {t("servers.loadNext", { n: pageSize })}
          </Button>
        )
      )}
    </div>
  );
}
