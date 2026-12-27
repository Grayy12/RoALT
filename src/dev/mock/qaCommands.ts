import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { preview } from "./previewFlags";

export async function handleQa(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "qa_status":
    case "qa_sign_out":
      return {
        visible: preview.has("qaBuild") || preview.has("qaVisible"),
        build: preview.has("qaBuild"),
        user:
          preview.has("qaBuild") && !preview.has("qaLocked") && cmd === "qa_status"
            ? { id: "4864506063", name: "QAtester_Neon" }
            : null,
        leaseUntil: null,
        locked: preview.has("qaLocked"),
        preQa: !preview.has("qaNoSnapshot"),
      };
    case "qa_code_start":
      await sleep(600);
      if (/nobody/i.test(String(args.name))) return fail("invalid", `No Roblox user is called "${args.name}".`);
      return { code: "apple river cloud maple stone", user: { id: "4864506063", name: args.name } };
    case "qa_code_finish":
      await sleep(600);
      return fail(
        "invalid",
        "RoALT can't see the code in your Roblox About text yet. Check that you saved it and that everyone can see your bio, then try again.",
      );
    case "qa_sign_in":
    case "qa_back_to_stable":
      return null;
    default:
      return next(cmd, args);
  }
}
