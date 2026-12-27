import type { AccountSummary } from "../../../api";
import { t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { ago, StandingTag, Status } from "../shared";

export function StatusLine({
  account: a,
  checking,
  onValidate,
}: {
  account: AccountSummary;
  checking: boolean;
  onValidate?: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 min-h-7">
      <span className="flex items-center gap-2 min-w-0">
        <span className="flex-none">
          <Status status={a.status} checking={checking} swap />
        </span>
        <StandingTag account={a} />
        <span className="meta truncate">
          {a.statusCheckedAt
            ? t("accounts.detail.checked", { when: ago(a.statusCheckedAt) })
            : t("accounts.notValidated")}
          {a.refreshedAt ? ` · ${t("accounts.detail.refreshed", { when: ago(a.refreshedAt) })}` : ""}
        </span>
      </span>
      {onValidate && (
        <Button size="sm" variant="ghost" icon="refresh" busy={checking} onClick={onValidate}>
          {t("accounts.menu.validate")}
        </Button>
      )}
    </div>
  );
}
