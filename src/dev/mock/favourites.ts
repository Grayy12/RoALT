import type { Favourite, LaunchTarget } from "../../api";

const favSeed: [string, LaunchTarget, number[]][] = [
  ["Sky Islands", { kind: "place", placeId: 4410028153, launchData: null }, [1, 2, 3]],
  ["Sky Islands · VIP", { kind: "shareLink", code: "7c1f0e9a2b4d4e61", linkType: "Server" }, [1]],
  ["Mega Obby", { kind: "place", placeId: 7719004215, launchData: null }, [5]],
  ["Follow @nova_builds", { kind: "followUser", userId: 2840197733 }, [2]],
  ["Roblox home page", { kind: "home" }, [2]],
];

export let favourites: Favourite[] = favSeed.map(([name, t, accountIds], i) => ({
  id: i + 1,
  name,
  target: t,
  accountIds,
  inTray: i === 0,
  sortOrder: i,
  options: { sameServer: i === 0 ? "randomPublic" : null, fpsCap: i === 0 ? 30 : null, groupIds: [], hotkey: "" },
}));

export const setFavourites = (next: Favourite[]) => {
  favourites = next;
};
