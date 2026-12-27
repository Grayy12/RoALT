import { first } from "./db.js";
import { bearer, refuse } from "./http.js";
import { RUN_TTL_MS } from "./quotas.js";
import { equalStrings, RUN_ID, sha256 } from "./tokens.js";

export function ipKey(request, env) {
  return sha256(`${env.IP_SALT ?? ""}:${request.headers.get("cf-connecting-ip") ?? "unknown"}`);
}

export async function publicLimit(request, env) {
  const { success } = await env.PUBLIC_LIMIT.limit({ key: await ipKey(request, env) });
  if (!success) refuse(429, "rate_limited", { "retry-after": "60" });
}

export function requireGameKey(request, env) {
  if (!env.GAME_KEY || !equalStrings(bearer(request), env.GAME_KEY)) refuse(401, "bad_key");
}

export async function ownedRun(request, env, id, now) {
  if (!RUN_ID.test(id)) refuse(404, "no_run");
  const row = await first(env.DB, "SELECT * FROM runs WHERE id = ?", id);
  if (!row) refuse(404, "no_run");
  if (!equalStrings(await sha256(bearer(request)), row.secret_hash)) refuse(401, "bad_secret");
  return { ...row, expired: now - row.created_at > RUN_TTL_MS };
}
