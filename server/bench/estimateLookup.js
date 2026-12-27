import { all } from "./db.js";
import { estimate } from "./estimate.js";
import { refuse } from "./http.js";
import { PRESETS } from "./presets.js";

function estimateQuery(p) {
  const preset = p.get("preset") ?? "P";
  const query = {
    cpu: p.get("cpu") ?? "",
    gpu: p.get("gpu") ?? "",
    threads: Number(p.get("threads")),
    ram_gb: Number(p.get("ram")),
    vram_gb: Number(p.get("vram") ?? 0),
    integrated: p.get("integrated") === "1" || p.get("integrated") === "true" ? 1 : 0,
  };
  if (!(preset in PRESETS) || !query.cpu || !query.gpu || !(query.threads > 0) || !(query.ram_gb > 0))
    refuse(400, "bad_request");
  return { preset, query };
}

function verifiedFor(env, preset) {
  return all(
    env.DB,
    "SELECT r.n, r.hw_key, h.threads, h.ram_gb, h.vram_gb, h.integrated FROM results r JOIN hardware h ON h.id = r.hw_id WHERE r.preset = ? AND r.status = 'verified' AND r.battery = 0",
    preset,
  );
}

export async function estimateFor(env, p) {
  const { preset, query } = estimateQuery(p);
  return { preset, ...estimate(query, await verifiedFor(env, preset)) };
}

export async function estimatesFor(env, list) {
  const asked = list.map((q) => estimateQuery(new URLSearchParams(q)));
  const verified = new Map();
  for (const { preset } of asked) if (!verified.has(preset)) verified.set(preset, await verifiedFor(env, preset));
  return asked.map(({ preset, query }) => ({ preset, ...estimate(query, verified.get(preset)) }));
}
