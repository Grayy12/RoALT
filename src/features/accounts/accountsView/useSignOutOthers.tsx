import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, type VaultMode } from "../../../api";
import { qk } from "../../../data";
import { t } from "../../../i18n";
import { ConfirmDialog } from "../../../ui/Dialog";
import { toast, toastError } from "../../../ui/Toast";
import { PasswordDialog } from "../../vault/PasswordDialog";

export function useSignOutOthers(vaultMode: VaultMode) {
  const qc = useQueryClient();
  const [signOutIds, setSignOutIds] = useState<number[] | null>(null);
  const signOut = useMutation({
    mutationFn: ({ ids, password }: { ids: number[]; password?: string }) => api.accountsSignOutOthers(ids, password),
    meta: { quiet: true },
    onSuccess: (r) =>
      toast(
        [
          t("accounts.signOut.done", { n: r.done }),
          r.skipped.length > 0 && t("accounts.signOut.skipped", { names: r.skipped.join(", ") }),
          r.failed.length > 0 && t("accounts.signOut.failed", { names: r.failed.join("; ") }),
        ]
          .filter(Boolean)
          .join(" · "),
        r.failed.length ? "error" : "ok",
        r.failed.length > 0,
      ),
    onSettled: () => qc.invalidateQueries({ queryKey: qk.accounts }),
  });
  const ask = (ids: number[]) => {
    if (!signOut.isPending) setSignOutIds(ids);
  };
  const dialog =
    vaultMode === "master" ? (
      <PasswordDialog
        open={signOutIds !== null}
        onClose={() => setSignOutIds(null)}
        title={t("accounts.signOut.title")}
        text={t("accounts.signOut.text")}
        submitLabel={t("accounts.signOut.confirm")}
        current
        onSubmit={({ current }) => signOut.mutateAsync({ ids: signOutIds ?? [], password: current })}
      />
    ) : (
      <ConfirmDialog
        open={signOutIds !== null}
        onClose={() => setSignOutIds(null)}
        onConfirm={() => {
          setSignOutIds(null);
          if (signOutIds) signOut.mutate({ ids: signOutIds }, { onError: toastError });
        }}
        busy={signOut.isPending}
        title={t("accounts.signOut.title")}
        text={t("accounts.signOut.text")}
        confirmLabel={t("accounts.signOut.confirm")}
      />
    );
  return { ask, dialog };
}
