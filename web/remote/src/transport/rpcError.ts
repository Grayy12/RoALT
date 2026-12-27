export class RpcError extends Error {
  constructor(
    message: string,
    readonly code: string | null,
  ) {
    super(message);
  }
}

export const PLUS_HINT = "This needs Remote Plus. Buy it in RoALT on that PC.";

export function rpcErrText(code: string | null | undefined, error: string | null | undefined): string {
  if (code === "rate_limited") return "This PC is getting too many requests. Wait a moment and try again.";
  if (code === "previews_off") return "This PC has live previews turned off for View-only devices.";
  if (code === "plus_required") return PLUS_HINT;
  if (code === "vault_locked") return "Unlock RoALT on the PC first.";
  return error || code || "Command failed";
}
