import type { AccountSummary } from "../../api";
import { Chips } from "./picker/Chips";
import { List } from "./picker/List";
import { Menu } from "./picker/Menu";
import type { Picks } from "./picker/picks";
import { Tiles } from "./picker/Tiles";
import "./launch.css";

export type AccountPickerProps =
  | ({ variant: "tiles"; onAdd: () => void; onAccounts: () => void; className?: string } & Picks)
  | ({ variant: "chips" } & Picks)
  | ({ variant: "list" } & Picks)
  | { variant: "menu"; accounts: AccountSummary[]; label: string; onPick: (id: number) => void; onAdd: () => void };

export function AccountPicker(props: AccountPickerProps) {
  switch (props.variant) {
    case "tiles":
      return <Tiles {...props} />;
    case "chips":
      return <Chips {...props} />;
    case "list":
      return <List {...props} />;
    case "menu":
      return <Menu {...props} />;
  }
}
