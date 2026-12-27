import { lazy, Suspense } from "react";
import type { AccountSummary } from "../../api";
import { useInstances } from "../../data";
import type { useHomeTabs } from "../../features/dashboard/homeLayout";

const AccountRail = lazy(() =>
  import("../../features/dashboard/AccountRail").then((m) => ({ default: m.AccountRail })),
);

export function SideAccountRail({
  width,
  accounts,
  home,
  onHome,
  onOpen,
  onAdd,
}: {
  width: number;
  accounts: AccountSummary[];
  home: ReturnType<typeof useHomeTabs>;
  onHome: boolean;
  onOpen: () => void;
  onAdd: () => void;
}) {
  const instances = useInstances().data ?? [];
  return (
    <Suspense fallback={null}>
      <AccountRail
        width={width}
        accounts={accounts}
        instances={instances}
        home={home}
        onHome={onHome}
        onOpen={onOpen}
        onAdd={onAdd}
      />
    </Suspense>
  );
}
