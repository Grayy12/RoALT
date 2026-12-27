import { all, first } from "./db.js";
import { ramBucket, withoutOutliers } from "./estimate.js";
import { refuse } from "./http.js";
import { PRESETS } from "./presets.js";
import { RUN_ID } from "./tokens.js";

const CARD_SELECT = `SELECT r.run_id, r.preset, r.n, r.more, r.limit_by, r.status, r.reasons, r.etw, r.stability, r.battery, r.hw_key, r.settings_code, r.created_at,
  h.cpu, h.threads, h.ram_gb, h.gpu, h.vram_gb, h.integrated FROM results r JOIN hardware h ON h.id = r.hw_id`;

function card(r) {
  return {
    id: r.run_id,
    preset: r.preset,
    n: r.n,
    more: r.more === 1,
    limit: r.limit_by,
    status: r.status,
    reasons: JSON.parse(r.reasons),
    etw: r.etw === 1,
    stability: r.stability,
    battery: r.battery === 1,
    hardware: {
      cpu: r.cpu,
      threads: r.threads,
      ramGb: r.ram_gb,
      gpu: r.gpu,
      vramGb: r.vram_gb,
      integrated: r.integrated === 1,
    },
    date: new Date(r.created_at).toISOString(),
    settingsCode: r.settings_code,
  };
}

function outlierFree(rows) {
  const byKey = new Map();
  for (const r of rows) byKey.set(r.hw_key, [...(byKey.get(r.hw_key) ?? []), r]);
  const kept = [];
  for (const group of byKey.values()) {
    const allowed = withoutOutliers(group.map((r) => r.n));
    const lo = allowed[0];
    const hi = allowed[allowed.length - 1];
    kept.push(...group.filter((r) => r.n >= lo && r.n <= hi));
  }
  return kept;
}

export async function hallPage(env, p, pageSize) {
  const preset = p.get("preset") ?? "P";
  const sort = p.get("sort") ?? "best";
  if (!(preset in PRESETS) || !["best", "cleanest", "all"].includes(sort)) refuse(400, "bad_request");
  const page = Math.max(0, Number.parseInt(p.get("page") ?? "0", 10) || 0);
  const cpu = (p.get("cpu") ?? "").toLowerCase();
  const gpu = (p.get("gpu") ?? "").toLowerCase();
  const ram = p.get("ram") ?? "";
  const status = sort === "all" ? "" : "AND r.status = 'verified' AND r.battery = 0";
  let rows = await all(
    env.DB,
    `${CARD_SELECT} WHERE r.preset = ? ${status} ORDER BY r.created_at DESC LIMIT 5000`,
    preset,
  );
  rows = rows.filter(
    (r) =>
      (!cpu || r.cpu.toLowerCase().includes(cpu)) &&
      (!gpu || r.gpu.toLowerCase().includes(gpu)) &&
      (!ram || ramBucket(r.ram_gb) === ram),
  );
  if (sort === "best") rows = outlierFree(rows).sort((a, b) => b.n - a.n || a.created_at - b.created_at);
  if (sort === "cleanest")
    rows = rows.filter((r) => r.stability !== null).sort((a, b) => b.stability - a.stability || b.n - a.n);
  const slice = rows.slice(page * pageSize, (page + 1) * pageSize);
  return { preset, sort, page, total: rows.length, cards: slice.map(card) };
}

export async function cardFor(env, id) {
  if (!RUN_ID.test(id)) refuse(404, "no_result");
  const row = await first(env.DB, `${CARD_SELECT} WHERE r.run_id = ?`, id);
  if (!row) refuse(404, "no_result");
  return card(row);
}
