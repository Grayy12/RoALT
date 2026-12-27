import { fail, type Args, type NextHandler } from "./commandHandler";
import { instances, instancesChanged } from "./instances";
import { settings } from "./settings";
import { fakeShot, ghosts, previewForced, shots, thumbReply } from "./thumbnails";

export async function handleWindows(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "instance_thumbs":
      return null;
    case "instance_thumbnail": {
      const i = instances.find((x) => x.id === args.id);
      if (!i) return fail("notFound", "Not found.");
      if (i.state === "exited" || i.state === "starting") return thumbReply(i, 2, args.known);
      const forced = previewForced.get(i.id);
      if (forced === "pending" || forced === "unsupported")
        return thumbReply(i, forced === "pending" ? 3 : 4, args.known);
      if (forced === "minimized") return thumbReply(i, 1, args.known, shots.get(i.id));
      if (forced !== "stale" && args.maxW > 0) shots.set(i.id, fakeShot(i, Math.min(args.maxW, i.micro ? 320 : 800)));
      return thumbReply(i, 0, args.known, shots.get(i.id));
    }
    case "instance_show": {
      const i = instances.find((x) => x.id === args.id && x.state !== "exited");
      if (!i) return fail("notFound", "Not found.");
      if (args.what === "minimize") ghosts.add(i.id);
      else ghosts.delete(i.id);
      return null;
    }
    case "instances_show_all":
      if (args.what === "focus") return fail("invalid", "Only one client can be in front.");
      for (const i of instances)
        if (args.what === "minimize") ghosts.add(i.id);
        else ghosts.delete(i.id);
      return null;
    case "instance_micro": {
      const i = instances.find((x) => x.id === args.id && x.state !== "exited");
      if (!i) return fail("notFound", "Not found.");
      if (i.state === "starting") return fail("invalid", "That client hasn't started yet, or has closed.");
      i.micro = args.on;
      instancesChanged();
      return args.on ? (args.size ?? [settings.microWidth, settings.microHeight]) : [800, 600];
    }
    case "monitors":
      return [
        { id: String.raw`\\.\DISPLAY1`, width: 2560, height: 1440, primary: true },
        { id: String.raw`\\.\DISPLAY2`, width: 1920, height: 1080, primary: false },
      ];
    case "layout_preview_stop":
      return null;
    case "layout_preview":
      if (settings.windowLayout === "off") return fail("invalid", "Pick Fit or Tiny to see where the windows go.");
      return null;
    case "instances_tile": {
      const shown = instances.filter((i) => i.state !== "exited" && i.state !== "starting" && !ghosts.has(i.id));
      if (args.micro)
        shown.forEach((i) => {
          i.micro = true;
        });
      instancesChanged();
      return shown.length;
    }
    default:
      return next(cmd, args);
  }
}
