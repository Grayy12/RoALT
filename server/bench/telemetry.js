import { requireGameKey } from "./access.js";
import { first } from "./db.js";
import { isInt, isText, orNull } from "./fields.js";
import { body, json, refuse } from "./http.js";
import { MAX_SLOTS, MAX_WINDOWS_PER_SLOT, RUN_TTL_MS, TELEMETRY_MAX_BYTES } from "./quotas.js";
import { RUN_ID } from "./tokens.js";

const HIST_BUCKETS = 48;

function checkWindow(w) {
  return (
    RUN_ID.test(w?.run) &&
    isInt(w.slot, 0, MAX_SLOTS - 1) &&
    isInt(w.t0, 0, 9e15) &&
    isInt(w.t1, w.t0 + 1, 9e15) &&
    typeof w.rendering === "boolean" &&
    isInt(w.frames, 0, 1e6) &&
    isInt(w.prerender, 0, 1e6) &&
    isInt(w.heartbeat, 0, 1e6) &&
    Array.isArray(w.hist) &&
    w.hist.length === HIST_BUCKETS &&
    w.hist.every((c) => isInt(c, 0, 65535))
  );
}

export async function telemetry(request, env, now) {
  requireGameKey(request, env);
  const input = await body(request, TELEMETRY_MAX_BYTES);
  if (
    !isInt(input.placeVersion, 1, 1e9) ||
    !isText(input.workloadHash, 128) ||
    !Array.isArray(input.windows) ||
    !input.windows.every(checkWindow)
  ) {
    refuse(400, "bad_request");
  }
  const perSlot = new Map();
  for (const w of input.windows) {
    const key = `${w.run}:${w.slot}`;
    perSlot.set(key, (perSlot.get(key) ?? 0) + 1);
    if (perSlot.get(key) > MAX_WINDOWS_PER_SLOT) refuse(413, "too_many_windows");
  }
  const runs = new Map();
  for (const id of new Set(input.windows.map((w) => w.run))) {
    const row = await first(env.DB, "SELECT planned_max, created_at, closed_at FROM runs WHERE id = ?", id);
    if (!row) refuse(404, "no_run");
    if (now - row.created_at > RUN_TTL_MS) refuse(410, "expired");
    if (row.closed_at !== null) refuse(409, "closed");
    runs.set(id, row);
  }
  const statements = [];
  for (const w of input.windows) {
    if (w.slot >= runs.get(w.run).planned_max) refuse(400, "slot");
    statements.push(
      env.DB.prepare(
        `INSERT OR IGNORE INTO windows (run_id, slot, t0, t1, rendering, frames, prerender, heartbeat, hist, ft_med, cpu_med, gpu_med, mem_total, mem_tags, ping, focused, quality, vw, vh, place_version, workload_hash, received_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      ).bind(
        w.run,
        w.slot,
        w.t0,
        w.t1,
        w.rendering ? 1 : 0,
        w.frames,
        w.prerender,
        w.heartbeat,
        JSON.stringify(w.hist),
        orNull(w.ftMed),
        orNull(w.cpuMed),
        orNull(w.gpuMed),
        orNull(w.memTotal),
        w.memTags && typeof w.memTags === "object" ? JSON.stringify(w.memTags).slice(0, 1024) : null,
        orNull(w.ping),
        w.focused ? 1 : 0,
        isInt(w.quality, 0, 21) ? w.quality : null,
        isInt(w.vw, 0, 16384) ? w.vw : null,
        isInt(w.vh, 0, 16384) ? w.vh : null,
        input.placeVersion,
        input.workloadHash,
        now,
      ),
    );
  }
  statements.push(
    env.DB.prepare(
      "INSERT INTO meta (key, value) VALUES ('lab_version', ?) ON CONFLICT (key) DO UPDATE SET value = MAX(value, excluded.value)",
    ).bind(input.placeVersion),
  );
  await env.DB.batch(statements);
  return json(202, { stored: input.windows.length });
}
