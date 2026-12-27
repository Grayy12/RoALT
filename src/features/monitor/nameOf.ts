import type { AccountSummary, Instance } from "../../api";
import { t } from "../../i18n";
import { accountName } from "../accounts/shared";

export const nameOf = (i: Instance, a?: AccountSummary) =>
  a ? accountName(a) : t("monitor.accountId", { id: i.accountId });
