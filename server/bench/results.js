import { ownedRun, requireGameKey } from "./access.js";
import { all, first, run } from "./db.js";
import { hwKey } from "./estimate.js";
import { isInt, isNum, isText } from "./fields.js";
import { body, json, refuse } from "./http.js";
import { LIMITS, settingsCode } from "./presets.js";
import { MAX_SLOTS, PUBLIC_MAX_BYTES, RESULT_MAX_BYTES } from "./quotas.js";
import { validate } from "./validate.js";

function checkResult(input) {
  const hw = input.hardware;
  const stepsOk =
    Array.isArray(input.steps) &&
    input.steps.length > 0 &&
    input.steps.length <= MAX_SLOTS &&
    input.steps.every(
      (s) =>
        isInt(s?.n, 1, MAX_SLOTS) &&
        isInt(s.t0, 0, 9e15) &&
        isInt(s.t1, s.t0 + 1, 9e15) &&
        (s.etw === undefined || (s.etw && typeof s.etw === "object")),
    );
  return (
    stepsOk &&
    isInt(input.n, 0, MAX_SLOTS) &&
    typeof input.more === "boolean" &&
    LIMITS.includes(input.limit) &&
    typeof input.ac === "boolean" &&
    isNum(input.baselineCpuPct, 0, 100) &&
    input.hold &&
    typeof input.hold.passed === "boolean" &&
    hw &&
    isText(hw.cpu, 100) &&
    isInt(hw.threads, 1, 1024) &&
    isNum(hw.ramGb, 1, 4096) &&
    isText(hw.gpu, 100) &&
    isNum(hw.vramGb, 0, 1024) &&
    typeof hw.integrated === "boolean" &&
    isText(hw.osBuild, 32)
  );
}

async function hardwareId(db, hw) {
  const values = [hw.cpu, hw.threads, hw.ramGb, hw.gpu, hw.vramGb, hw.integrated ? 1 : 0, hw.osBuild];
  await run(
    db,
    "INSERT OR IGNORE INTO hardware (cpu, threads, ram_gb, gpu, vram_gb, integrated, os_build) VALUES (?, ?, ?, ?, ?, ?, ?)",
    ...values,
  );
  return (
    await first(
      db,
      "SELECT id FROM hardware WHERE cpu = ? AND threads = ? AND ram_gb = ? AND gpu = ? AND vram_gb = ? AND integrated = ? AND os_build = ?",
      ...values,
    )
  ).id;
}

export async function postResult(request, env, id, now) {
  const owned = await ownedRun(request, env, id, now);
  if (owned.expired) refuse(410, "expired");
  if (owned.closed_at !== null) refuse(409, "closed");
  const input = await body(request, RESULT_MAX_BYTES);
  if (!checkResult(input)) refuse(400, "rejected");
  const windows = await all(
    env.DB,
    "SELECT slot, t0, t1, frames, place_version, workload_hash FROM windows WHERE run_id = ?",
    id,
  );
  const meta = await first(env.DB, "SELECT value FROM meta WHERE key = 'lab_version'");
  const verdict = validate(input, windows, { placeVersion: meta?.value ?? 0, workloadHash: env.WORKLOAD_HASH });
  const hwId = await hardwareId(env.DB, input.hardware);
  const key = hwKey({ cpu: input.hardware.cpu, gpu: input.hardware.gpu, ram_gb: input.hardware.ramGb });
  await env.DB.batch([
    env.DB.prepare(
      `INSERT INTO results (run_id, preset, n, more, limit_by, status, reasons, etw, stability, battery, hw_id, hw_key, steps, settings_code, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).bind(
      id,
      owned.preset,
      input.n,
      input.more ? 1 : 0,
      input.limit,
      verdict.status,
      JSON.stringify(verdict.reasons),
      verdict.etw ? 1 : 0,
      verdict.stability,
      input.ac ? 0 : 1,
      hwId,
      key,
      JSON.stringify(input.steps.map((s) => ({ n: s.n, t0: s.t0, t1: s.t1 }))),
      settingsCode(owned.preset),
      now,
    ),
    env.DB.prepare("UPDATE runs SET closed_at = ? WHERE id = ?").bind(now, id),
  ]);
  return json(201, {
    runId: id,
    status: verdict.status,
    reasons: verdict.reasons,
    etw: verdict.etw,
    stability: verdict.stability,
    settingsCode: settingsCode(owned.preset),
  });
}

export async function publicResult(request, env, now) {
  requireGameKey(request, env);
  const input = await body(request, PUBLIC_MAX_BYTES);
  const s = input.scores;
  const score = (v) => v === undefined || v === null || isInt(v, 1, 20000);
  if (
    !isText(input.class, 64) ||
    !isInt(input.quality, 1, 10) ||
    !isInt(input.placeVersion, 1, 1e9) ||
    !s ||
    !score(s.overall) ||
    !score(s.graphics) ||
    !score(s.cpu) ||
    !s.tests ||
    typeof s.tests !== "object"
  ) {
    refuse(400, "bad_request");
  }
  await run(
    env.DB,
    "INSERT INTO public_results (class, quality, overall, graphics, cpu, tests, place_version, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    input.class,
    input.quality,
    s.overall ?? null,
    s.graphics ?? null,
    s.cpu ?? null,
    JSON.stringify(s.tests).slice(0, 2048),
    input.placeVersion,
    now,
  );
  return json(201, { ok: true });
}
