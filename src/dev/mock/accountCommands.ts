import { headshot, infos, makeInfo, NO_HEADSHOT } from "./accountInfo";
import { accounts, addFake, changed, find, setAccounts } from "./accounts";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { instances } from "./instances";
import { presenceOf } from "./presence";
import { reauth } from "./vault";

let cancelLogin: (() => void) | null = null;
const FAKE_COOKIE =
  "_|WARNING:-DO-NOT-SHARE-THIS.--DEV-PREVIEW-FAKE-VALUE|_" + "0F1E2D3C4B5A69788796A5B4C3D2E1F0".repeat(6);

export async function handleAccounts(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "accounts_list":
      return structuredClone(accounts);
    case "account_add_cookie":
      await sleep(700);
      if (/bad/i.test(args.cookie))
        return fail("cookieInvalid", "This cookie is not valid or has expired. Sign in again.");
      return addFake(`pasted_${accounts.length + 1}`);
    case "accounts_import_cookies": {
      const found = [...new Set(String(args.text).match(/_\|WARNING:-DO-NOT-SHARE-THIS\.[^\s"';,:]*/g) ?? [])];
      if (!found.length)
        return fail("invalid", "No .ROBLOSECURITY cookies found. Each starts with _|WARNING:-DO-NOT-SHARE-THIS.");
      await sleep(400 * found.length);
      const bad = found.filter((c) => /bad/i.test(c)).length;
      found.slice(bad).forEach(() => addFake(`imported_${accounts.length + 1}`));
      return {
        added: found.length - bad,
        updated: 0,
        skipped: 0,
        failed: bad,
        settings: null,
        failures: bad ? ["Line 1: This cookie is not valid or has expired. Sign in again."] : [],
      };
    }
    case "accounts_import_ram":
      await sleep(1200);
      ["ram_alt_1", "ram_alt_2", "ram_alt_3"].forEach(addFake);
      return {
        added: 3,
        updated: 1,
        skipped: 0,
        failed: 1,
        settings: null,
        failures: ["ram_alt_4: This cookie is not valid or has expired. Sign in again."],
      };
    case "account_add_login": {
      const closed = await new Promise<boolean>((done) => {
        cancelLogin = () => done(true);
        setTimeout(() => done(false), args.username ? 2500 : 3500);
      });
      cancelLogin = null;
      if (closed) return fail("cancelled", "Cancelled.");
      if (/^bad/i.test(args.username ?? "")) return fail("invalid", "Roblox refused this sign-in.");
      return addFake(args.username ?? `fresh_login_${accounts.length + 1}`);
    }
    case "account_login_cancel":
      cancelLogin?.();
      return null;
    case "account_sign_in_again": {
      const a = find(args.id);
      if (!a) return fail("notFound", "Not found.");
      const closed = await new Promise<boolean>((done) => {
        cancelLogin = () => done(true);
        setTimeout(() => done(false), 2500);
      });
      cancelLogin = null;
      if (closed) return fail("cancelled", "Cancelled.");
      if (a.status === "challenged")
        return fail("invalid", `That signed in as someone_else, not ${a.username}. Nothing was changed.`);
      Object.assign(a, { status: "valid", statusCheckedAt: Date.now(), refreshedAt: Date.now() });
      return structuredClone(a);
    }
    case "accounts_robux":
      return accounts.filter((_, i) => i % 3 !== 2).map((a, i) => [a.id, [1840, 12, 0, 25_300, 96, 410][i % 6]]);
    case "account_update": {
      const a = find(args.id);
      if (!a) return fail("notFound", "Not found.");
      const p = args.patch;
      if (/["'&|<>^]/.test(p.launchArgs ?? ""))
        return fail("invalid", "Launch arguments can't contain that character.");
      if (p.fpsCap && p.fpsCap < 5) return fail("invalid", "The FPS cap must be 0 (off) or 5 to 360.");
      const badFlag = Object.keys(p.customFlags ?? {}).find((k) => !/^\w{1,128}$/.test(k));
      if (badFlag !== undefined)
        return fail("invalid", `"${badFlag}" isn't an FFlag name: use 1 to 128 letters, digits or _.`);
      if (p.main) for (const o of accounts) o.main = false;
      const { clearClientLimits, ...rest } = p;
      Object.assign(
        a,
        rest,
        p.launchArgs === undefined ? {} : { launchArgs: p.launchArgs.trim() || null },
        p.fpsCap === undefined ? {} : { fpsCap: p.fpsCap || null },
        clearClientLimits ? { clientLimits: null } : {},
        p.profile === undefined ? {} : { profile: Object.keys(p.profile).length ? p.profile : null },
      );
      changed();
      return structuredClone(a);
    }
    case "accounts_reorder":
      (args.ids as number[]).forEach((id, i) => {
        const a = find(id);
        if (a) a.sortOrder = i;
      });
      changed();
      return null;
    case "accounts_remove":
      setAccounts(accounts.filter((a) => !args.ids.includes(a.id)));
      changed();
      return null;
    case "accounts_validate": {
      const ids: number[] = args.ids ?? accounts.map((a) => a.id);
      for (const id of ids) {
        await sleep(250);
        const a = find(id);
        if (a && a.status === "unknown") a.status = "valid";
        if (a) a.statusCheckedAt = Date.now();
      }
      changed();
      return structuredClone(accounts);
    }
    case "accounts_befriend": {
      const n = accounts.filter((a) => args.ids.includes(a.id) && a.status === "valid").length;
      await sleep(400);
      return { added: (n * (n - 1)) / 2, already: 0, failed: 0, challenged: [] };
    }
    case "accounts_sign_out_others": {
      await reauth(args.password);
      const live = new Set(instances.filter((i) => i.state !== "exited").map((i) => i.accountId));
      const picked = accounts.filter((a) => args.ids.includes(a.id));
      await sleep(400 * picked.length);
      return {
        done: picked.filter((a) => !live.has(a.id)).length,
        skipped: picked.filter((a) => live.has(a.id)).map((a) => a.username),
        failed: [],
      };
    }
    case "account_reveal_cookie":
      await reauth(args.password);
      return FAKE_COOKIE;
    case "account_copy_cookie":
      await reauth(args.password);
      return null;
    case "accounts_export_cookies": {
      await reauth(args.password);
      const n = accounts.filter((a) => !args.accountIds || args.accountIds.includes(a.id)).length;
      await sleep(300);
      return {
        path: "C:\\Users\\you\\AppData\\Roaming\\RoALT\\exports\\RoALT-cookies-20261104-211500.txt",
        count: n,
        skipped: 0,
        deletesAt: Date.now() + 600_000,
      };
    }
    case "cookie_export_delete":
      return 1;
    case "cookie_export_reveal":
      return null;

    case "account_info": {
      const a = find(args.id);
      if (!a) return fail("notFound", "Not found.");
      await sleep(args.refresh ? 900 : 600);
      if (args.refresh || !infos.has(a.id)) infos.set(a.id, makeInfo(a));
      return structuredClone(infos.get(a.id));
    }
    case "account_info_cached": {
      const a = find(args.id);
      if (!a) return fail("notFound", "Not found.");
      return infos.has(a.id) ? structuredClone(infos.get(a.id)) : null;
    }
    case "accounts_headshots":
      await sleep(300);
      return accounts.filter((a) => a.id !== NO_HEADSHOT).map((a) => ({ accountId: a.id, url: headshot(a.userId) }));
    case "accounts_presence":
      await sleep(250);
      return accounts
        .filter((a) => (args.ids as number[]).includes(a.id) && a.status === "valid")
        .map((a) => ({ accountId: a.id, presence: presenceOf(a) }));
    default:
      return next(cmd, args);
  }
}
