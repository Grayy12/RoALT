import type { AccountSummary } from "../../../api";

export type Picks = {
  accounts: AccountSummary[];
  picked: number[];
  onPicked: (ids: number[]) => void;
  label: string;
};

export const matches = (a: AccountSummary, needle: string) =>
  `${a.alias}\n${a.displayName}\n@${a.username}\n${a.userId}`.toLowerCase().includes(needle);
