import type { AccountSummary, JoinCandidate, Presence } from "../../api";

export const SKY: Presence = {
  kind: "inGame",
  lastLocation: "Sky Islands",
  placeId: 4410028153,
  rootPlaceId: 4410028153,
  universeId: 1559201384,
  gameId: "8f3a1c2e-77b0-4c1d-9e52-0b6c1d3fa911",
};
export const OBBY: Presence = {
  kind: "inGame",
  lastLocation: "Mega Obby",
  placeId: 7719004215,
  rootPlaceId: 7719004215,
  universeId: 2650339475,
  gameId: "1c0e9b44-3a2f-4f6e-a1d8-55e0c2b97a03",
};
const plain = (kind: Presence["kind"], lastLocation: string | null = null): Presence => ({
  kind,
  lastLocation,
  placeId: null,
  rootPlaceId: null,
  universeId: null,
  gameId: null,
});
const PRESENCE: Record<number, Presence> = {
  1: SKY,
  2: plain("online", "Website"),
  3: SKY,
  5: OBBY,
  7: plain("studio", "Studio"),
};
export const presenceOf = (a: AccountSummary) => PRESENCE[a.id] ?? plain("offline");

export const FRIENDS: JoinCandidate[] = [
  { userId: 1203994411, username: "skyrunner_k", displayName: "Kai", accountId: null, presence: SKY },
  {
    userId: 998120347,
    username: "mossy_bricks",
    displayName: "Moss",
    accountId: null,
    presence: { ...OBBY, placeId: null, gameId: null },
  },
  {
    userId: 3001772200,
    username: "lunatrades",
    displayName: "Luna",
    accountId: null,
    presence: plain("online", "Website"),
  },
];
