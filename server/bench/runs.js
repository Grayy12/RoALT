import { ipKey, ownedRun } from "./access.js";
import { all } from "./db.js";
import { isInt, isText } from "./fields.js";
import { body, json, refuse } from "./http.js";
import { PRESETS } from "./presets.js";
import { HOUR, MAX_SLOTS, RUN_TTL_MS, RUNS_PER_HOUR } from "./quotas.js";
import { b64url, runId, sha256 } from "./tokens.js";

export async function startRun(request, env, now) {
  const input = await body(request, 4096);
  if (
    !(input.preset in PRESETS) ||
    !isInt(input.plannedMax, 1, MAX_SLOTS) ||
    !isText(input.roaltVersion, 32) ||
    !/^\d{1,20}$/.test(String(input.labPlaceId ?? ""))
  ) {
    refuse(400, "bad_request");
  }
  const key = await ipKey(request, env);
  const recent = await all(env.DB, "SELECT at FROM rate WHERE key = ? AND at > ? ORDER BY at", key, now - HOUR);
  if (recent.length >= RUNS_PER_HOUR) {
    refuse(429, "rate_limited", { "retry-after": String(Math.ceil((recent[0].at + HOUR - now) / 1000)) });
  }
  const id = runId();
  const secret = b64url(crypto.getRandomValues(new Uint8Array(32)));
  await env.DB.batch([
    env.DB.prepare("INSERT INTO rate (key, at) VALUES (?, ?)").bind(key, now),
    env.DB.prepare(
      "INSERT INTO runs (id, secret_hash, preset, planned_max, roalt_version, lab_place_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    ).bind(id, await sha256(secret), input.preset, input.plannedMax, input.roaltVersion, String(input.labPlaceId), now),
  ]);
  return json(201, {
    runId: id,
    runSecret: secret,
    labPlaceId: String(input.labPlaceId),
    launchData: { v: 1, r: id, k: "{slot}", p: input.preset, m: 0 },
    targets: PRESETS[input.preset].targets,
    expiresAt: now + RUN_TTL_MS,
  });
}

export async function live(request, env, id, url, now) {
  await ownedRun(request, env, id, now);
  const since = Number(url.searchParams.get("since") ?? 0) || 0;
  const rows = await all(
    env.DB,
    "SELECT slot, t0, t1, rendering, frames, prerender, heartbeat, hist, ft_med FROM windows WHERE run_id = ? AND t1 > ? ORDER BY t0",
    id,
    since,
  );
  return json(200, { windows: rows.map((r) => ({ ...r, hist: JSON.parse(r.hist), rendering: r.rendering === 1 })) });
}

export async function deleteRun(request, env, id, now) {
  await ownedRun(request, env, id, now);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM windows WHERE run_id = ?").bind(id),
    env.DB.prepare("DELETE FROM results WHERE run_id = ?").bind(id),
    env.DB.prepare("DELETE FROM runs WHERE id = ?").bind(id),
  ]);
  return json(200, { deleted: id });
}
