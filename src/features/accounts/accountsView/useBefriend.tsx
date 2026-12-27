import { useMemo, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { api, type AccountSummary } from "../../../api";
import { t } from "../../../i18n";
import { ConfirmDialog } from "../../../ui/Dialog";
import { toast } from "../../../ui/Toast";

export function useBefriend(checkedIds: number[], byId: Map<number, AccountSummary>) {
  const [befriendOpen, setBefriendOpen] = useState(false);
  const friendable = useMemo(
    () => checkedIds.filter((id) => byId.get(id)?.status === "valid").length,
    [checkedIds, byId],
  );
  const mainToBefriend = useMemo(
    () => checkedIds.map((id) => byId.get(id)).find((a) => a?.main && a.status === "valid"),
    [checkedIds, byId],
  );
  const befriend = useMutation({
    mutationFn: (ids: number[]) => api.accountsBefriend(ids),
    onSuccess: (r) => {
      const names = r.challenged
        .map((id) => byId.get(id)?.username)
        .filter(Boolean)
        .join(", ");
      toast(
        [
          t("accounts.toast.befriended", { count: r.added }),
          r.already && t("accounts.toast.alreadyFriends", { count: r.already }),
          r.failed && t("accounts.toast.befriendFailed", { count: r.failed }),
          names && t("accounts.toast.befriendCaptcha", { names }),
        ]
          .filter(Boolean)
          .join(" · "),
        r.failed ? "error" : "ok",
        r.challenged.length > 0,
      );
    },
  });
  const dialog = (
    <ConfirmDialog
      open={befriendOpen}
      onClose={() => setBefriendOpen(false)}
      onConfirm={() => {
        setBefriendOpen(false);
        befriend.mutate(checkedIds);
      }}
      busy={befriend.isPending}
      title={t("accounts.befriendTitle")}
      text={
        <>
          {t("accounts.befriendText", { count: friendable, pairs: (friendable * (friendable - 1)) / 2 })}
          {mainToBefriend && (
            <p className="alert mt-2">{t("accounts.removeMainWarning", { name: `@${mainToBefriend.username}` })}</p>
          )}
        </>
      }
      confirmLabel={t("accounts.befriend")}
    />
  );
  return { ask: () => setBefriendOpen(true), dialog, friendable, pending: befriend.isPending };
}
