import type { ModItem } from "../../bindings/ModItem";
import type { ModsLast } from "../../bindings/ModsLast";
import type { ModsList } from "../../bindings/ModsList";
import { sleep } from "./clock";
import type { Args, NextHandler } from "./commandHandler";
import { preview } from "./previewFlags";

let mods: ModItem[] = [
  {
    id: "6f1c2a4e-0d3b-4c8a-9e7f-1a2b3c4d5e6f",
    name: "Night Sky",
    author: "skyrunner_k",
    version: "1.2",
    description: "A starry sky and a dark moon.",
    on: true,
    files: 8,
    bytes: 2_621_440,
  },
  {
    id: "8a9b0c1d-2e3f-4a5b-8c7d-9e0f1a2b3c4d",
    name: "Classic Oof",
    author: "",
    version: "",
    description: "",
    on: false,
    files: 1,
    bytes: 18_432,
  },
];
let modsLast: ModsLast | null = null;
if (preview.get("mods") === "none") mods = [];
if (preview.get("mods") === "bootstrapper")
  modsLast = { applied: false, note: "Roblox runs through a bootstrapper, which has its own mods." };

export async function handleMods(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "mods_list":
      await sleep(150);
      return { mods, last: modsLast } satisfies ModsList;
    case "mods_import": {
      await sleep(700);
      const name =
        String(args.path)
          .split(/[\\/]/)
          .pop()!
          .replace(/\.zip$/i, "") || "Mod";
      mods = [
        {
          id: crypto.randomUUID(),
          name,
          author: "",
          version: "",
          description: "",
          on: true,
          files: 23,
          bytes: 4_194_304,
        },
        ...mods,
      ];
      return { name, files: 23, skipped: 2 };
    }
    case "mods_export":
      await sleep(400);
      return null;
    case "mods_export_name":
      return `${mods.find((m) => m.id === args.id)?.name ?? "mod"}.zip`;
    case "mods_remove":
      mods = mods.filter((m) => m.id !== args.id);
      return null;
    case "mods_set_on":
      mods = mods.map((m) => (m.id === args.id ? { ...m, on: !!args.on } : m));
      return null;
    case "mods_reorder":
      mods = (args.ids as string[]).map((id) => mods.find((m) => m.id === id)!).filter(Boolean);
      return null;
    default:
      return next(cmd, args);
  }
}
