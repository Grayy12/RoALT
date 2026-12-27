import type { AccountInfo, AccountSummary } from "../../../api";
import { browseAs } from "../../../app/navigation";
import { t, type Key } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { checkup, type Check, type CheckState } from "../checkup";

const CHECK_LABEL: Record<Check["id"], Key> = {
  twoStep: "accounts.checkup.twoStep",
  recovery: "accounts.checkup.recovery",
  email: "accounts.checkup.email",
  pin: "accounts.checkup.pin",
};
const CHECK_MARK: Record<CheckState, ["dot" | "diamond" | "ring", string, Key]> = {
  ok: ["dot", "var(--ok)", "accounts.checkup.ok"],
  missing: ["diamond", "var(--attention)", "accounts.checkup.missing"],
  unknown: ["ring", "var(--fg-3)", "accounts.checkup.unknown"],
};

export function Checkup({ account: a, d }: { account: AccountSummary; d: AccountInfo }) {
  return (
    <div className="flex flex-col gap-2.5">
      {a.main && <p className="meta">{t("accounts.checkup.recommended")}</p>}
      {checkup(d).map((c) => {
        const [shape, color, word] = CHECK_MARK[c.state];
        return (
          <div key={c.id} className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
            <span className="flex-[1_1_150px] min-w-0 flex items-center gap-2">
              <span aria-hidden="true" className="status-mark" data-shape={shape} style={{ color }} />
              <span className="min-w-0 flex flex-col break-words">
                <span>{t(CHECK_LABEL[c.id])}</span>
                {c.id === "recovery" && (
                  <span className="text-[13px] text-fg-3">{t("accounts.checkup.recoveryHint")}</span>
                )}
              </span>
            </span>
            <span className="ms-auto flex flex-none items-center gap-2">
              <span className="text-fg-2" title={c.state === "unknown" ? t("accounts.detail.noAnswer") : undefined}>
                {t(word)}
              </span>
              {c.state === "missing" && (
                <Button size="sm" iconEnd="external" onClick={() => browseAs(a.id, c.fix)}>
                  {t("accounts.checkup.fix")}
                </Button>
              )}
            </span>
          </div>
        );
      })}
    </div>
  );
}
