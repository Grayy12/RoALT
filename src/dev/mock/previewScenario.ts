import { emit } from "@tauri-apps/api/event";
import { accounts, find, setAccounts } from "./accounts";
import { startBatch } from "./batchRun";
import { track } from "./clientLifecycle";
import { setFavourites } from "./favourites";
import { groups } from "./groups";
import { instances, instancesChanged } from "./instances";
import { singleton } from "./multiInstance";
import { preview } from "./previewFlags";
import { settings } from "./settings";
import { previewForced } from "./thumbnails";
import { findLimit, quickCheck } from "./tunerRuns";
import { vault } from "./vault";

if (preview.has("locked")) vault.locked = true;
if (preview.has("fresh")) {
  setAccounts([]);
  groups.length = 0;
  setFavourites([]);
  vault.mode = "dpapi";
}
if (preview.has("norecovery")) vault.recovery = "";
if (preview.has("public")) settings.allowPublicNetworks = false;
const themeArg = preview.get("theme");
if (themeArg === "light" || themeArg === "dark" || themeArg === "system") settings.theme = themeArg;
if (preview.get("lang")) settings.language = preview.get("lang")!;
const accentArg = preview.get("accent")?.replace(/^#/, "");
if (accentArg && /^[0-9a-f]{6}$/i.test(accentArg)) settings.accent = `#${accentArg.toLowerCase()}`;
if (preview.get("layout") === "side") settings.tabLayout = "side";
if (preview.has("simple") || preview.has("fresh")) settings.advancedMode = false;
if (preview.has("rolimons")) settings.rolimonsValues = true;
if (preview.has("closeask")) setTimeout(() => void emit("app://close-ask"), 1500);
if (preview.get("news") === "off") settings.news = false;
const tunerArg = preview.get("tuner");
if (tunerArg === "off" || tunerArg === "watch") settings.tuner = { ...settings.tuner, mode: tunerArg };
if (tunerArg === "nomain") setAccounts(accounts.map((a) => ({ ...a, main: false })));
if (preview.get("run") === "check") setTimeout(() => void quickCheck(), 1500);
if (preview.get("run") === "ramp") {
  const free = accounts.filter((a) => !a.main && !instances.some((i) => i.accountId === a.id && i.state !== "exited"));
  setTimeout(
    () =>
      void findLimit({
        accountIds: free.slice(0, 3).map((a) => a.id),
        target: "server",
        alternate: true,
        closeLast: true,
      }),
    1500,
  );
}
if (preview.get("bandwidth") === "lapsed") settings.bandwidthKbps = 2500;
const extra = Math.min(5000, Number(preview.get("accounts")) || 0);
for (let n = 0; n < extra; n++) {
  const id = accounts.length + 1;
  accounts.push({
    ...accounts[1],
    id,
    userId: 7_000_000_000 + n,
    username: `bulk_alt_${n + 1}`,
    displayName: `Bulk ${n + 1}`,
    alias: "",
    sortOrder: id,
    main: false,
    favourite: false,
    fpsCap: null,
    groupIds: n % 3 ? [3] : [],
  });
}
const clientsArg = Math.min(60, Number(preview.get("clients")) || 0);
const mainScene = preview.get("main");
if (clientsArg || mainScene) {
  singleton.strangerRunning = false;
  singleton.lockHeld = true;
  const want = clientsArg || 4;
  for (let n = accounts.length; n < want + 1; n++) {
    accounts.push({
      ...accounts[1],
      id: n + 1,
      userId: 7_100_000_000 + n,
      username: `stage_alt_${n + 1}`,
      displayName: `Alt ${n + 1}`,
      alias: "",
      sortOrder: n + 1,
      main: false,
      favourite: false,
      fpsCap: null,
      groupIds: [],
    });
  }
  const ids = accounts
    .filter((a) => !(mainScene === "away" && a.main))
    .slice(0, want)
    .map((a) => a.id);
  const tracked = ids.map((id, n) =>
    track(id, 9000 + n, { kind: "place", placeId: 1818, launchData: null }, 1818, false),
  );
  const main = tracked.find((i) => find(i.accountId)?.main);
  setTimeout(() => {
    if (!main) return;
    if (mainScene === "held") main.held = true;
    if (mainScene === "loading") main.state = "joining";
    if (mainScene === "minimized") previewForced.set(main.id, "minimized");
    instancesChanged();
  }, 4500);
}
if (preview.get("scenario") === "busy") {
  singleton.strangerRunning = false;
  singleton.lockHeld = true;
  [1, 2, 7].forEach((id, n) =>
    setTimeout(
      () => track(id, 9000 + n, { kind: "place", placeId: 1818, launchData: null }, 1818, id === 7),
      200 + n * 180,
    ),
  );
  setTimeout(
    () =>
      void startBatch({
        accountIds: [3, 5, 8],
        target: { kind: "place", placeId: 1818, launchData: null },
        delayMs: 6000,
        sameServer: "off",
        fpsCap: null,
      }),
    1600,
  );
}
