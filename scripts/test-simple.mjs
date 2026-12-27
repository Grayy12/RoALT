import assert from "node:assert/strict";
import {
  advancedActive,
  basicsOf,
  clearPatch,
  exemptMain,
  firstMissing,
  fpsPatch,
  inheritedMute,
  mutePatch,
  friendHidden,
  friendRows,
  isPrivateLink,
  joinFrom,
  joinTarget,
  launchable,
  searchable,
} from "../src/features/simple/rules.ts";

const acct = (over) => ({ id: 1, status: "valid", standing: "good", ...over });
assert.equal(launchable(acct({}), new Set()), "ok");
assert.equal(launchable(acct({}), new Set([1])), "playing");
assert.equal(launchable(acct({ standing: "banned" }), new Set()), "banned");
assert.equal(launchable(acct({ status: "unknown" }), new Set()), "check");
assert.equal(launchable(acct({ status: "expired" }), new Set()), "signIn");

const friend = (userId, over, accountId = null) => ({
  userId,
  accountId,
  displayName: `f${userId}`,
  presence: { kind: "inGame", placeId: 11, rootPlaceId: 10, gameId: "job", ...over },
});
const here = friend(1, {});
const elsewhere = friend(2, { placeId: 20, rootPlaceId: 20 });
const hidden = friend(3, { gameId: null });
const offline = friend(4, { kind: "offline" });
const chosenOwn = friend(5, {}, 7);
assert.deepEqual(
  friendRows([elsewhere, here, offline, chosenOwn], 10, [7]).map((c) => c.userId),
  [1, 2],
);
assert.equal(friendHidden(hidden), true);
assert.deepEqual(joinTarget(10, { kind: "friend", friend: here }), { kind: "server", placeId: 11, jobId: "job" });
assert.deepEqual(joinTarget(10, { kind: "friend", friend: hidden }), { kind: "followUser", userId: 3 });
assert.equal(joinTarget(10, { kind: "friend", friend: null }), null);
assert.equal(joinTarget(undefined, { kind: "public" }), null);
assert.equal(joinTarget(10, { kind: "private", server: { accessCode: null }, link: null }), null);

const place = { kind: "place", placeId: 10, launchData: null };
const server = { kind: "server", placeId: 10, jobId: "job" };
const share = { kind: "shareLink", code: "c", linkType: "PrivateServer" };
assert.equal(joinFrom(place).join.kind, "public");
assert.equal(joinFrom({ ...place, launchData: "x" }).join.kind, "link");
assert.deepEqual(joinFrom(server), { placeId: 10, join: { kind: "link", target: server } });
assert.equal(joinFrom(share).join.kind, "private");
assert.equal(isPrivateLink(share), true);
assert.equal(isPrivateLink(place), false);
assert.equal(firstMissing(0, 10, { kind: "public" }), 0);
assert.equal(firstMissing(1, undefined, { kind: "public" }), 1);
assert.equal(firstMissing(1, undefined, joinFrom(share).join), 2);
assert.equal(firstMissing(2, 10, { kind: "public" }), 2);
const home = joinFrom({ kind: "home" });
assert.deepEqual(home, { placeId: null, join: { kind: "home" } });
assert.deepEqual(joinTarget(undefined, home.join), { kind: "home" });
assert.equal(firstMissing(1, undefined, home.join), 1, "the home page has no server to pick");

assert.equal(searchable("a"), false);
assert.equal(searchable("pet"), true);
assert.equal(searchable("x".repeat(51)), false);
assert.equal(searchable("https://www.roblox.com/games/920587237"), false);

const own = { profile: { muteOnLaunch: true, fpsCap: 0 } };
assert.deepEqual(fpsPatch(own, 0), { fpsCap: 0, profile: { muteOnLaunch: true, fpsCap: 0 } });
assert.equal(fpsPatch(own, 30).profile.fpsCap, undefined);
assert.deepEqual(JSON.parse(JSON.stringify(clearPatch(own, "fpsCap"))), { fpsCap: 0, profile: { muteOnLaunch: true } });
assert.deepEqual(JSON.parse(JSON.stringify(clearPatch(own, "mute"))), { profile: { fpsCap: 0 } });

const settings = {
  lowGraphics: true,
  fpsCap: 30,
  muteOnLaunch: false,
  autoRejoin: true,
  autoRestartOnCrash: false,
  antiAfk: { enabled: true },
};
const plain = {
  main: false,
  fullQuality: false,
  allowDisconnect: false,
  fpsCap: null,
  profile: null,
  clientLimits: null,
};
const basics = (over, run = {}, groupMute = null, s = settings) =>
  basicsOf(s, { ...plain, ...over }, { ...plain, ...over, ...run }, groupMute);
assert.deepEqual(basics({}), {
  lowGraphics: true,
  graphicsLocked: false,
  fpsCap: 30,
  mute: false,
  muteLocked: false,
  rejoin: true,
  rejoinLocked: false,
  idle: true,
});
assert.equal(basics({ fullQuality: true }).lowGraphics, false);
assert.equal(basics({}, { fullQuality: true }).graphicsLocked, true);
assert.equal(basics({}, { allowDisconnect: true }).rejoinLocked, true);
assert.equal(basics({}, { fpsCap: 15 }).fpsCap, 15);
assert.equal(basics({ profile: { fpsCap: 0 } }, { fpsCap: 15 }).fpsCap, 0);
assert.equal(basics({ clientLimits: { antiAfk: false } }).idle, false);

const muting = { ...settings, muteOnLaunch: true };
const mutes = (over, groupMute = null, run = {}) => basics(over, run, groupMute, muting).mute;
assert.equal(mutes({}), true);
assert.equal(mutes({ main: true }), false);
assert.equal(mutes({ main: true }, true), true);
assert.equal(mutes({}, false), false);
assert.equal(mutes({ profile: { muteOnLaunch: true } }, false), true);
assert.equal(mutes({ main: true, profile: { muteOnLaunch: true } }), true);
assert.equal(mutes({ profile: { muteOnLaunch: true } }, true, { fullQuality: true }), false);
assert.equal(inheritedMute(muting, { main: true }, null), false);
assert.equal(exemptMain({ main: true }, null), true);
assert.equal(
  exemptMain({ main: true }, false) ||
    exemptMain({ main: true, profile: { muteOnLaunch: false } }, null) ||
    exemptMain({ main: false }, null),
  false,
);
assert.deepEqual(mutePatch({ profile: { fpsCap: 5 } }, true), { profile: { fpsCap: 5, muteOnLaunch: true } });

const quiet = {
  memThrottle: { mb: 0 },
  adaptive: { enabled: false },
  tuner: { mode: "off" },
  launchArgs: "",
  customFlags: {},
};
assert.equal(advancedActive(quiet), false);
assert.equal(advancedActive(quiet, [{ enabled: false }]), false);
assert.equal(advancedActive(quiet, [{ enabled: false }, { enabled: true }]), true);

console.log("simple mode rules OK");
