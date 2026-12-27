import { emit } from "@tauri-apps/api/event";
import { accounts } from "./accounts";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { settings } from "./settings";
import { fakeRecoveryCode, normalCode, vault } from "./vault";

export async function handleVault(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "vault_status":
      return {
        mode: vault.mode,
        locked: vault.locked,
        needsMasterSetup: false,
        accounts: accounts.length,
        autoLockMinutes: settings.autoLockMinutes,
        hasRecovery: !!vault.recovery,
      };
    case "vault_unlock":
      await sleep(450);
      if (args.password !== vault.password) return fail("wrongPassword", "Wrong password.");
      vault.locked = false;
      return null;
    case "vault_lock":
      if (vault.mode === "master") vault.locked = true;
      void emit("vault://locked");
      return null;
    case "vault_set_mode": {
      await sleep(400);
      if (vault.mode === "master" && args.currentPassword !== vault.password)
        return fail("wrongPassword", "Wrong password.");
      if (args.mode === "master") {
        if (!args.newPassword || args.newPassword.length < 8) return fail("invalid", "Use at least 8 characters.");
        vault.password = args.newPassword;
      } else vault.recovery = "";
      vault.mode = args.mode;
      return null;
    }
    case "vault_recovery_create":
      await sleep(800);
      if (args.currentPassword !== vault.password) return fail("wrongPassword", "Wrong password.");
      return (vault.recovery = fakeRecoveryCode());
    case "vault_recover": {
      await sleep(1200);
      if (!vault.recovery || normalCode(args.code) !== normalCode(vault.recovery))
        return fail("wrongPassword", "Wrong password.");
      if (args.newPassword.length < 8) return fail("invalid", "Use at least 8 characters.");
      vault.password = args.newPassword;
      vault.locked = false;
      return (vault.recovery = fakeRecoveryCode());
    }
    case "vault_recovery_save":
    case "vault_recovery_copy":
      if (normalCode(args.code).length !== 9) return fail("invalid", "That isn't a recovery code.");
      return null;
    default:
      return next(cmd, args);
  }
}
