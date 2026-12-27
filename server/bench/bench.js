import { publicLimit } from "./access.js";
import { estimateFor } from "./estimateLookup.js";
import { cardFor, hallPage } from "./hall.js";
import { cors, json, Refusal } from "./http.js";
import { DAY, HALL_PAGE, WINDOW_TTL_MS } from "./quotas.js";
import { postResult, publicResult } from "./results.js";
import { deleteRun, live, startRun } from "./runs.js";
import { telemetry } from "./telemetry.js";

export async function handle(request, env, now) {
  const url = new URL(request.url);
  const path = url.pathname;
  const method = request.method;
  const open = cors(request);
  try {
    if (method === "OPTIONS")
      return new Response(null, { status: 204, headers: { ...open, "access-control-allow-methods": "GET" } });
    if (method === "POST" && path === "/v1/runs") return await startRun(request, env, now);
    if (method === "POST" && path === "/v1/lab/telemetry") return await telemetry(request, env, now);
    if (method === "POST" && path === "/v1/public/results") return await publicResult(request, env, now);
    if (method === "GET" && path === "/v1/hall") {
      await publicLimit(request, env);
      return json(200, await hallPage(env, url.searchParams, HALL_PAGE), {
        ...open,
        "cache-control": "public, max-age=60",
      });
    }
    if (method === "GET" && path === "/v1/estimate") {
      await publicLimit(request, env);
      return json(200, await estimateFor(env, url.searchParams), { ...open, "cache-control": "public, max-age=300" });
    }
    const runMatch = /^\/v1\/runs\/([^/]+)(\/live|\/result)?$/.exec(path);
    if (runMatch) {
      const [, id, tail] = runMatch;
      if (method === "GET" && tail === "/live") return await live(request, env, id, url, now);
      if (method === "POST" && tail === "/result") return await postResult(request, env, id, now);
      if (method === "DELETE" && !tail) return await deleteRun(request, env, id, now);
    }
    const resultMatch = /^\/v1\/results\/([^/]+)$/.exec(path);
    if (method === "GET" && resultMatch) {
      await publicLimit(request, env);
      return json(200, await cardFor(env, resultMatch[1]), open);
    }
    return json(404, { error: "not found", code: "not_found" });
  } catch (error) {
    if (error instanceof Refusal)
      return json(
        error.status,
        { error: error.code, code: error.code },
        { ...(method === "GET" ? open : {}), ...error.headers },
      );
    console.error(error);
    return json(500, { error: "internal", code: "internal" });
  }
}

export async function cleanup(env, now) {
  await env.DB.batch([
    env.DB.prepare("DELETE FROM rate WHERE at <= ?").bind(now - DAY),
    env.DB.prepare("DELETE FROM windows WHERE received_at <= ?").bind(now - WINDOW_TTL_MS),
    env.DB.prepare(
      "DELETE FROM runs WHERE closed_at IS NULL AND created_at <= ? AND id NOT IN (SELECT run_id FROM results)",
    ).bind(now - DAY),
  ]);
}
