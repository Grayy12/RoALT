import { newLicense, newSecret, remoteKey, parseRemoteKey, LICENSE } from "./keys.js";
import { effectivePlan, equalText, LIVE_SUBSCRIPTION } from "./paddle.js";
import { fail, json, readJson, bearer, b64url, sha256hex, billingLink } from "./http.js";

const SECOND = 1000;
const DAY = 86_400_000;
const BODY_MAX = 4 * 1024;
const MAX_LABEL = 40;
const UNPAID_KEEP_MS = 30 * DAY;
const HEX64 = /^[0-9a-f]{64}$/;
const PC_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const utf8 = new TextEncoder();

const signers = new Map();

function signer(jwkText) {
  if (!signers.has(jwkText)) {
    const jwk = JSON.parse(jwkText);
    signers.set(
      jwkText,
      crypto.subtle
        .importKey("jwk", jwk, { name: "ECDSA", namedCurve: "P-256" }, false, ["sign"])
        .then((key) => ({ kid: jwk.kid, key })),
    );
  }
  return signers.get(jwkText);
}

async function signToken(env, claims) {
  const { kid, key } = await signer(env.REMOTE_TOKEN_JWK);
  const part = (value) => b64url(utf8.encode(JSON.stringify(value)));
  const head = `${part({ alg: "ES256", kid })}.${part(claims)}`;
  const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, utf8.encode(head));
  return `${head}.${b64url(new Uint8Array(signature))}`;
}

async function licensed(request, env) {
  const key = parseRemoteKey(bearer(request));
  if (!key) fail(401, "invalid_key");
  const row = await env.DB.prepare("SELECT * FROM remote_licenses WHERE id = ?").bind(key.license).first();
  if (!row || !equalText(await sha256hex(key.secret), row.secret_hash)) fail(401, "invalid_key");
  return row;
}

function siteOf(ip) {
  if (!ip.includes(":")) return ip;
  const [head, tail = ""] = ip.split("::");
  const left = head.split(":").filter(Boolean);
  const right = tail.split(":").filter(Boolean);
  const gap = ip.includes("::") ? Array(8 - left.length - right.length).fill("0") : [];
  return [...left, ...gap, ...right].slice(0, 4).join(":");
}

async function createLicense(request, env, now) {
  const { success } = await env.LICENSE_LIMIT.limit({
    key: siteOf(request.headers.get("cf-connecting-ip") ?? "unknown"),
  });
  if (!success) fail(429, "rate_limited", { "retry-after": "60" });
  const { secretHash } = await readJson(request, BODY_MAX);
  if (typeof secretHash !== "string" || !HEX64.test(secretHash)) fail(400, "bad_request");
  const license = newLicense();
  await env.DB.prepare("INSERT INTO remote_licenses (id, secret_hash, created_at) VALUES (?, ?, ?)")
    .bind(license, secretHash, now)
    .run();
  return json(201, { license });
}

async function checkout(request, env, now) {
  const { license } = await readJson(request, BODY_MAX);
  if (typeof license !== "string" || !LICENSE.test(license)) fail(404, "not_found");
  const row = await env.DB.prepare("SELECT plan, plan_until FROM remote_licenses WHERE id = ?").bind(license).first();
  if (!row) fail(404, "not_found");
  const { month_price: price, eur } = env.REMOTE_PLUS;
  if (!price) fail(503, "not_for_sale");
  return json(200, {
    environment: env.PADDLE_ENV,
    token: env.PADDLE_CLIENT_TOKEN,
    price,
    eur,
    plus: effectivePlan(row, now) === "plus",
  });
}

const cleanLabel = (value) =>
  Array.from(typeof value === "string" ? value.replace(/\p{C}/gu, "").trim() : "")
    .slice(0, MAX_LABEL)
    .join("");

const liveSubscription = (env, license) =>
  env.DB.prepare(
    `SELECT paddle_sub, period_end, ends_at FROM remote_subs WHERE license_id = ? AND status IN (${LIVE_SUBSCRIPTION.map(() => "?").join(", ")}) ORDER BY occurred_at DESC LIMIT 1`,
  )
    .bind(license, ...LIVE_SUBSCRIPTION)
    .first();

async function bindPc(env, license, pcId, label, now) {
  const { pcs, slot_days: slotDays } = env.REMOTE_PLUS;
  const seenAfter = now - slotDays * DAY;
  const bound = await env.DB.prepare(
    `INSERT INTO remote_pcs (license_id, pc_id, label, last_seen) SELECT ?, ?, ?, ?
     WHERE EXISTS (SELECT 1 FROM remote_pcs WHERE license_id = ? AND pc_id = ? AND last_seen > ?)
        OR (SELECT COUNT(*) FROM remote_pcs WHERE license_id = ? AND last_seen > ?) < ?
     ON CONFLICT (license_id, pc_id) DO UPDATE SET label = excluded.label, last_seen = excluded.last_seen`,
  )
    .bind(license, pcId, label, now, license, pcId, seenAfter, license, seenAfter, pcs)
    .run();
  if (bound.meta.changes) return;
  const { results } = await env.DB.prepare(
    "SELECT pc_id, label, last_seen FROM remote_pcs WHERE license_id = ? AND last_seen > ? ORDER BY last_seen DESC",
  )
    .bind(license, seenAfter)
    .all();
  fail(409, "pc_limit", {}, { pcs: results.map((p) => ({ pcId: p.pc_id, label: p.label, lastSeen: p.last_seen })) });
}

async function token(request, env, now) {
  const row = await licensed(request, env);
  const { pcId, label } = await readJson(request, BODY_MAX);
  if (typeof pcId !== "string" || !PC_ID.test(pcId)) fail(400, "bad_request");
  if (effectivePlan(row, now) !== "plus") fail(402, "not_plus");
  await bindPc(env, row.id, pcId, cleanLabel(label), now);
  const until = Math.min(now + env.REMOTE_PLUS.token_days * DAY, row.plan_until ?? Infinity);
  const exp = Math.floor(until / SECOND);
  const sub = await liveSubscription(env, row.id);
  const endsAt = row.plan_until ?? sub?.ends_at ?? null;
  return json(200, {
    token: await signToken(env, { v: 1, lic: row.id, pc: pcId, exp }),
    exp,
    renewsAt: endsAt === null ? (sub?.period_end ?? null) : null,
    endsAt,
  });
}

async function releasePc(request, env, pcId) {
  const row = await licensed(request, env);
  const gone = await env.DB.prepare("DELETE FROM remote_pcs WHERE license_id = ? AND pc_id = ?")
    .bind(row.id, pcId)
    .run();
  if (!gone.meta.changes) fail(404, "not_found");
  return new Response(null, { status: 204 });
}

async function billing(request, env) {
  const row = await licensed(request, env);
  if (!row.paddle_customer) fail(409, "no_subscription");
  const sub = await liveSubscription(env, row.id);
  return json(200, { url: await billingLink(env, row.paddle_customer, sub?.paddle_sub) });
}

export async function rekey(request, env) {
  const { license } = await readJson(request, BODY_MAX);
  if (typeof license !== "string" || !LICENSE.test(license)) fail(404, "not_found");
  const secret = newSecret();
  const [changed] = await env.DB.batch([
    env.DB.prepare("UPDATE remote_licenses SET secret_hash = ? WHERE id = ?").bind(await sha256hex(secret), license),
    env.DB.prepare("DELETE FROM remote_pcs WHERE license_id = ?").bind(license),
  ]);
  if (!changed.meta.changes) fail(404, "not_found");
  return json(200, { key: remoteKey(license, secret) });
}

export async function remote(request, env, now, path) {
  const route = `${request.method} ${path}`;
  if (route === "POST /v1/remote/licenses") return createLicense(request, env, now);
  if (route === "POST /v1/remote/checkout") return checkout(request, env, now);
  if (route === "POST /v1/remote/token") return token(request, env, now);
  if (route === "POST /v1/remote/billing") return billing(request, env);
  const pcId = path.startsWith("/v1/remote/pcs/") ? path.slice("/v1/remote/pcs/".length) : "";
  if (request.method === "DELETE" && PC_ID.test(pcId)) return releasePc(request, env, pcId);
  fail(404, "not_found");
}

export const cleanupRemote = (env, now) =>
  env.DB.batch([
    env.DB.prepare("DELETE FROM remote_licenses WHERE paid_at IS NULL AND created_at < ?").bind(now - UNPAID_KEEP_MS),
    env.DB.prepare("DELETE FROM remote_pcs WHERE last_seen <= ?").bind(now - env.REMOTE_PLUS.slot_days * DAY),
  ]);
