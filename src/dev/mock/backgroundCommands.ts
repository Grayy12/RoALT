import type { Args, NextHandler } from "./commandHandler";

let background = new ArrayBuffer(0);

export async function handleBackground(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "background_set": {
      if (new URLSearchParams(location.search).get("bg") === "gif") {
        const gce = [0x21, 0xf9, 4, 0, 100, 0, 0, 0];
        const frame = (lzw: number) => [...gce, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, lzw, 1, 0];
        const loop = [0x21, 0xff, 11, ...[..."NETSCAPE2.0"].map((ch) => ch.charCodeAt(0)), 3, 1, 0, 0, 0];
        const head = [..."GIF89a"].map((ch) => ch.charCodeAt(0));
        background = new Uint8Array([
          ...head,
          1,
          0,
          1,
          0,
          0x80,
          0,
          0,
          0x2a,
          0x1a,
          0x5e,
          0xf6,
          0xa6,
          0x5a,
          ...loop,
          ...frame(0x44),
          ...frame(0x4c),
          0x3b,
        ]).buffer;
        return null;
      }
      const c = document.createElement("canvas");
      c.width = 640;
      c.height = 400;
      const g = c.getContext("2d")!;
      const grad = g.createLinearGradient(0, 0, 640, 400);
      grad.addColorStop(0, "#2a1a5e");
      grad.addColorStop(0.5, "#c2416b");
      grad.addColorStop(1, "#f6a65a");
      g.fillStyle = grad;
      g.fillRect(0, 0, 640, 400);
      background = await new Promise<Blob>((ok) => c.toBlob((b) => ok(b!), "image/png")).then((b) => b.arrayBuffer());
      return null;
    }
    case "background_clear":
      background = new ArrayBuffer(0);
      return null;
    case "background_get":
      return background;
    default:
      return next(cmd, args);
  }
}
