import type { AccountSummary, Instance } from "../../../api";
import { t } from "../../../i18n";
import { accountName } from "../../accounts/shared";

export const clientName = (i: Instance, a: AccountSummary | undefined) =>
  a ? accountName(a) : t("dashboard.account", { id: i.accountId });
