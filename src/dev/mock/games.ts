import type { GameInfo, GameStats, PlayerStats } from "../../api";
import { OBBY } from "./presence";
import { fakeServers } from "./servers";

const ISLAND = `data:image/svg+xml,${encodeURIComponent(
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" fill="#7AB0FF"/><rect x="10" y="34" width="44" height="10" fill="#2E7D5B"/><rect x="18" y="44" width="28" height="8" fill="#8D5524"/><rect x="40" y="12" width="10" height="10" fill="#FFDBAC"/></svg>`,
)}`;
const GAMES: Record<number, [name: string, creator: string, universeId: number]> = {
  4410028153: ["Sky Islands", "Sky Islands Team", 1559201384],
  7719004215: ["Mega Obby", "ObbyWorks", 2650339475],
};
const ART_COLORS = ["#e4572e", "#17bebb", "#ffc914", "#2e86ab", "#76b041", "#a23b72", "#f18f01", "#5b5f97"];
export const art = (name: string) => {
  const n = [...name].reduce((a, c) => (a * 31 + c.charCodeAt(0)) >>> 0, 7);
  const [bg, fg] = [ART_COLORS[n % 8], ART_COLORS[(n + 1 + ((n >>> 3) % 7)) % 8]];
  const shape = [
    `<circle cx="75" cy="58" r="36" fill="${fg}"/>`,
    `<path d="M20 106 75 20l55 86z" fill="${fg}"/>`,
    `<rect x="38" y="22" width="74" height="66" rx="10" fill="${fg}" transform="rotate(12 75 55)"/>`,
  ][n % 3];
  return `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 150 150"><rect width="150" height="150" fill="${bg}"/>${shape}<rect y="112" width="150" height="38" fill="rgba(0,0,0,.45)"/><text x="75" y="138" font-family="Arial" font-weight="900" font-size="19" fill="#fff" text-anchor="middle">${name.split(" ")[0].toUpperCase()}</text></svg>`)}`;
};
export const CATALOG = [
  "Fruit Seas",
  "Fruit Battlegrounds",
  "Fruit Farm Tycoon",
  "Sky Islands",
  "Mega Obby",
  "Pet Valley",
  "Pet Catchers",
  "Pet Trading Plaza",
  "Tower Run",
  "Tower Defense Legends",
  "Mine Rush",
  "Tiny Kingdoms",
  "Neon Drift",
  "Garden Grow",
  "Steal An Egg",
  "Brick Battle",
  "Doors Below",
  "Speed Simulator",
  "Anime Arena",
  "Blade Duels",
  "Bee Garden",
  "Night Shift Survival",
  "Cafe Tycoon",
  "Driving District",
  "High School Life",
  "Escape The Lab",
];
export function fakeGame(placeId: number): GameInfo {
  const [name, creator, universeId] = GAMES[placeId] ?? [
    `Test Place ${placeId}`,
    "RoALT Dev",
    1_000_000 + (placeId % 9_000_000),
  ];
  return {
    placeId,
    universeId,
    rootPlaceId: placeId,
    name,
    creator,
    maxPlayers: 12,
    playing: fakeServers(placeId).reduce((n, s) => n + s.playing, 0),
    visits: (placeId % 997) * 1_000_003,
    iconUrl: art(name),
    privateServers: placeId !== OBBY.placeId,
  };
}
export function fakeStats(universeId: number): GameStats {
  const n = universeId % 97;
  const passNames = ["VIP", "Double Coins", "Radio", "Pet Slot", "Speed Coil", "Old Bundle"];
  const prices = [480, 299, 99, 150, 75, null];
  const badgeNames = [
    "Welcome",
    "First Island",
    "Sky High",
    "Collector",
    "Speedrunner",
    "Night Owl",
    "Builder",
    "Trader",
    "Champion",
    "Legend",
    "Mythic",
    "Impossible",
  ];
  return {
    universeId,
    playing: 12_000 + n * 140,
    visits: 4_535_560_984 - n * 1_000_003,
    favourites: 2_985_238 - n * 1_001,
    maxPlayers: 12,
    created: "2019-07-14T19:26:21.347Z",
    updated: new Date(Date.now() - 2 * 86_400_000).toISOString(),
    genre: "RPG",
    subgenre: n % 2 ? "Action RPG" : null,
    upVotes: 96_236 - n * 10,
    downVotes: 15_161 + n * 7,
    passes: passNames.map((name, i) => ({
      id: universeId * 10 + i,
      name,
      price: prices[i],
      iconUrl: i === 0 ? ISLAND : null,
    })),
    badges: badgeNames.map((name, i) => ({
      id: universeId * 100 + i,
      name,
      awarded: Math.round(5_000_000 / (i + 1) ** 2),
      awardedYesterday: Math.round(9_000 / (i + 1)),
      winRate: i === 11 ? 0 : 0.8 / (i + 1) ** 2.4,
      iconUrl: i === 0 ? ISLAND : null,
    })),
    morePasses: false,
    moreBadges: universeId === GAMES[7719004215][2],
    ageRating: {
      label: n % 2 ? "Mild" : "Minimal",
      minimumAge: n % 2 ? 9 : null,
      descriptors: n % 2 ? ["Violence (Repeated/Mild)", "Fear (Occasional/Mild)"] : [],
    },
    avatarType: n % 3 ? "MorphToR15" : "PlayerChoice",
    copying: false,
    places: 1 + (n % 15),
    servers: Math.ceil((12_000 + n * 140) / 12),
    groupMembers: n % 2 ? 19_677_072 - n * 1_000 : null,
    archived: universeId === GAMES[7719004215][2],
  };
}

export function fakePlayer(userId: number): PlayerStats {
  const n = userId % 97;
  return {
    userId,
    name: userId === 156 ? "builderman" : `Player${userId}`,
    displayName: userId === 156 ? "builderman" : `Player ${userId}`,
    verified: userId === 156,
    banned: false,
    created: "2006-03-08T17:17:52.900Z",
    headshotUrl: ISLAND,
    friends: 120 + n,
    followers: 69_896_436 - n,
    following: 3 + n,
    presence: { kind: n % 3 === 0 ? 2 : n % 3, place: n % 3 === 0 ? "Sky Islands" : null },
    groups: [
      { id: 8, name: "Builders Club", role: "Owner", members: 1_377_559 },
      { id: 3829, name: "Staff", role: "ROBLOX Staff", members: 302_968 },
    ],
    badges: [
      { id: 1, name: "Administrator", imageUrl: null },
      { id: 12, name: "Veteran", imageUrl: null },
    ],
    games: n % 2 ? [] : [{ universeId: 1559201384, placeId: 4410028153, name: "Sky Islands", visits: 24_854 }],
    moreGames: false,
  };
}
