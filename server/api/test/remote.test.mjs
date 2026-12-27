import { test, beforeEach, afterEach } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { handle, cleanup } from "../api.js";
import { newLicense, newSecret, remoteKey, parseRemoteKey } from "../keys.js";
import { hmacHex } from "../paddle.js";
import { licenseFrom, offerFor } from "../public/remote/remote.js";
import { d1, limiter } from "./fakes.mjs";

const T0 = Date.UTC(2026, 11, 22, 12);
const DAY = 86_400_000;
const ORIGIN = "https://api.test";
const SECRET = "pdl_ntfset_secret";
const PRICE = "pri_remote";
const JWK = execFileSync(
  process.execPath,
  [fileURLToPath(new URL("../../../scripts/remote-plus-key.mjs", import.meta.url))],
  { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
);
const pc = (n) => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const sha = (text) => createHash("sha256").update(text).digest("hex");

let env;
let realFetch;
let paddleCalls;

beforeEach(() => {
  paddleCalls = [];
  env = {
    DB: d1(),
    LICENSE_LIMIT: limiter(5),
    PLANS: { free: { bench_day: 1, pcs: 1 }, pro: { bench_day: 2, pcs: 1, price: "pri_pro" } },
    REMOTE_PLUS: { month_price: PRICE, eur: 3.99, pcs: 5, token_days: 7, slot_days: 14 },
    REMOTE_TOKEN_JWK: JWK,
    PADDLE_ENV: "sandbox",
    PADDLE_CLIENT_TOKEN: "test_token",
    PADDLE_API: "https://sandbox-api.paddle.test",
    PADDLE_API_KEY: "pdl_key",
    PADDLE_WEBHOOK_SECRET: SECRET,
    ADMIN_GH_IDS: "1",
  };
  realFetch = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    paddleCalls.push([String(url), JSON.parse(init.body)]);
    return Response.json({ data: { urls: { general: { overview: "https://customer-portal.paddle.com/x" } } } });
  };
});

afterEach(() => {
  globalThis.fetch = realFetch;
});

async function call(method, path, { body, key, now = T0, raw, headers = {} } = {}) {
  const request = new Request(`${ORIGIN}${path}`, {
    method,
    headers: { ...headers, ...(key ? { authorization: `Bearer ${key}` } : {}) },
    body: raw ?? (body === undefined ? undefined : JSON.stringify(body)),
  });
  const r = await handle(request, env, { waitUntil() {} }, now);
  const text = await r.text();
  return { status: r.status, headers: r.headers, body: text ? JSON.parse(text) : null };
}

async function newBuyer(now = T0) {
  const secret = newSecret();
  const made = await call("POST", "/v1/remote/licenses", { body: { secretHash: sha(secret) }, now });
  assert.equal(made.status, 201);
  const { license } = made.body;
  return { license, key: remoteKey(license, secret) };
}

async function webhook(event, now = T0) {
  const raw = JSON.stringify(event);
  const ts = Math.floor(now / 1000);
  const r = await call("POST", "/v1/paddle/webhook", {
    raw,
    now,
    headers: { "paddle-signature": `ts=${ts};h1=${await hmacHex(SECRET, `${ts}:${raw}`)}` },
  });
  assert.equal(r.status, 200, JSON.stringify(r.body));
}

let events = 0;
const sub = (license, status, { at = 0, end = 30 * DAY, id = "sub_1", price = PRICE, change = null } = {}) => ({
  event_id: `evt_${++events}`,
  event_type: "subscription.updated",
  occurred_at: new Date(T0 + at).toISOString(),
  data: {
    id,
    status,
    customer_id: "ctm_1",
    custom_data: { remote_license: license },
    items: [{ price: { id: price } }],
    current_billing_period: end === null ? null : { ends_at: new Date(T0 + end).toISOString() },
    scheduled_change: change,
  },
});
const adjustment = (action, { type = "full", status = "approved", id = "sub_1" } = {}) => ({
  event_id: `evt_${++events}`,
  event_type: "adjustment.updated",
  occurred_at: new Date(T0).toISOString(),
  data: { action, type, status, subscription_id: id, customer_id: "ctm_1" },
});

const token = (key, pcId = pc(1), now = T0, label = "Farm PC") =>
  call("POST", "/v1/remote/token", { key, now, body: { pcId, label } });
const licenseRow = (license) => env.DB.raw.prepare("SELECT * FROM remote_licenses WHERE id = ?").get(license);

test("a key carries its license and secret, and a typo fails its checksum", () => {
  const license = newLicense();
  const secret = newSecret();
  const key = remoteKey(license, secret);
  assert.match(key, /^rplus_[0-9A-Za-z]{71}$/);
  assert.deepEqual(parseRemoteKey(key), { license, secret });
  const at = 20;
  assert.equal(parseRemoteKey(key.slice(0, at) + (key[at] === "a" ? "b" : "a") + key.slice(at + 1)), null);
  assert.equal(parseRemoteKey(`${key}x`), null);
  assert.equal(parseRemoteKey(""), null);
});

test("licenses need a hash, start free, and are limited per address", async () => {
  assert.equal(
    (
      await call("POST", "/v1/remote/licenses", {
        body: { secretHash: "nope" },
        headers: { "cf-connecting-ip": "9.9.9.9" },
      })
    ).body.code,
    "bad_request",
  );
  const make = (ip) =>
    call("POST", "/v1/remote/licenses", { body: { secretHash: "a".repeat(64) }, headers: { "cf-connecting-ip": ip } });
  for (let i = 0; i < 5; i++) assert.equal((await make(`2001:db8:1:2::${i}`)).status, 201);
  assert.equal((await make("2001:db8:1:2:ffff::1")).status, 429);
  assert.equal((await make("2001:db8:1:3::1")).status, 201);
  assert.equal(
    env.DB.raw.prepare("SELECT COUNT(*) AS n FROM remote_licenses WHERE plan = 'free' AND paid_at IS NULL").get().n,
    6,
  );
});

test("a purchase turns the license into Plus and the token verifies offline", async () => {
  const { license, key } = await newBuyer();
  assert.equal((await token(key)).body.code, "not_plus");
  await webhook(sub(license, "active"));
  const r = await token(key);
  assert.equal(r.status, 200, JSON.stringify(r.body));
  assert.equal(r.body.renewsAt, T0 + 30 * DAY);
  assert.equal(r.body.endsAt, null);
  const [head, payload, signature] = r.body.token.split(".");
  const { d, kid, ...pub } = JSON.parse(JWK);
  const verifier = await crypto.subtle.importKey("jwk", pub, { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
  assert.ok(
    await crypto.subtle.verify(
      { name: "ECDSA", hash: "SHA-256" },
      verifier,
      Buffer.from(signature, "base64url"),
      Buffer.from(`${head}.${payload}`),
    ),
  );
  assert.deepEqual(JSON.parse(Buffer.from(head, "base64url")), { alg: "ES256", kid });
  assert.deepEqual(JSON.parse(Buffer.from(payload, "base64url")), {
    v: 1,
    lic: license,
    pc: pc(1),
    exp: (T0 + 7 * DAY) / 1000,
  });
});

test("a wrong, malformed or missing key is refused", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active"));
  assert.equal((await token(remoteKey(license, newSecret()))).body.code, "invalid_key");
  assert.equal((await token(remoteKey(newLicense(), newSecret()))).body.code, "invalid_key");
  assert.equal((await token("rplus_x")).status, 401);
  assert.equal((await token(undefined)).status, 401);
  assert.equal((await token(key, "not-a-pc")).body.code, "bad_request");
});

test("duplicate and late events change nothing; an unknown license or price is kept for the admin", async () => {
  const { license } = await newBuyer();
  const first = sub(license, "active", { at: 10 });
  await webhook(first);
  await webhook(first);
  await webhook(sub(license, "canceled", { at: 5, end: -DAY }));
  assert.equal(licenseRow(license).plan, "plus");
  assert.equal(licenseRow(license).plan_until, null);
  await webhook(sub(newLicense(), "active", { id: "sub_x" }));
  await webhook(sub(license, "active", { id: "sub_y", price: "pri_pro" }));
  assert.deepEqual(
    env.DB.raw
      .prepare("SELECT reason FROM paddle_orphans ORDER BY reason")
      .all()
      .map((r) => r.reason),
    ["unknown_license", "unknown_price"],
  );
});

test("nothing is sold or granted while no price is set", async () => {
  const { license, key } = await newBuyer();
  env.REMOTE_PLUS = { ...env.REMOTE_PLUS, month_price: "" };
  await webhook(sub(license, "active", { price: "" }));
  assert.equal((await token(key)).body.code, "not_plus");
  assert.equal((await call("POST", "/v1/remote/checkout", { body: { license } })).body.code, "not_for_sale");
});

test("a refund ends Plus at once, and later events of the refunded month don't bring it back", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active"));
  await webhook(adjustment("refund", { type: "partial" }));
  await webhook(adjustment("refund", { status: "pending_approval" }));
  assert.equal((await token(key)).status, 200);
  await webhook(adjustment("refund"));
  assert.equal((await token(key)).body.code, "not_plus");
  await webhook(
    sub(license, "active", {
      at: 1000,
      change: { action: "cancel", effective_at: new Date(T0 + 30 * DAY).toISOString() },
    }),
  );
  assert.equal((await token(key)).body.code, "not_plus");
  await webhook(sub(license, "active", { at: 30 * DAY, end: 60 * DAY }));
  assert.equal((await token(key, pc(1), T0 + 30 * DAY)).status, 200);
});

test("a chargeback on one of two subscriptions keeps the other", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active", { id: "sub_1" }));
  await webhook(sub(license, "active", { id: "sub_2", at: 5 }));
  await webhook(adjustment("chargeback", { id: "sub_2" }));
  assert.equal((await token(key)).status, 200);
  await webhook(adjustment("chargeback", { id: "sub_1" }));
  assert.equal((await token(key)).status, 402);
});

test("a failed payment keeps Plus for 7 days", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "past_due"));
  const r = await token(key, pc(1), T0 + 6 * DAY);
  assert.equal(r.body.endsAt, T0 + 7 * DAY);
  assert.equal(r.body.exp, (T0 + 7 * DAY) / 1000);
  assert.equal((await token(key, pc(1), T0 + 7 * DAY)).status, 402);
});

test("cancelling keeps Plus until the end of the paid month", async () => {
  const { license, key } = await newBuyer();
  const end = T0 + 10 * DAY;
  await webhook(
    sub(license, "active", { end: 10 * DAY, change: { action: "cancel", effective_at: new Date(end).toISOString() } }),
  );
  const waiting = await token(key);
  assert.deepEqual([waiting.body.renewsAt, waiting.body.endsAt], [null, end]);
  await webhook(sub(license, "canceled", { at: 1, end: 10 * DAY }));
  assert.equal((await token(key, pc(1), T0 + 8 * DAY)).body.exp, end / 1000);
  assert.equal((await token(key, pc(1), end)).status, 402);
});

test("the sixth PC is refused with the list; releasing one frees its place", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active"));
  for (let i = 1; i <= 5; i++) assert.equal((await token(key, pc(i), T0 + i, `PC ${i}`)).status, 200);
  assert.equal((await token(key, pc(1), T0 + 10)).status, 200);
  const sixth = await token(key, pc(6), T0 + 11);
  assert.equal(sixth.status, 409);
  assert.equal(sixth.body.code, "pc_limit");
  assert.equal(sixth.body.pcs.length, 5);
  assert.deepEqual(sixth.body.pcs.at(-1), { pcId: pc(2), label: "PC 2", lastSeen: T0 + 2 });
  assert.equal((await call("DELETE", `/v1/remote/pcs/${pc(2)}`, { key })).status, 204);
  assert.equal((await call("DELETE", `/v1/remote/pcs/${pc(2)}`, { key })).status, 404);
  assert.equal((await call("DELETE", `/v1/remote/pcs/${pc(3)}`)).status, 401);
  assert.equal((await token(key, pc(6), T0 + 12)).status, 200);
});

test("a PC unseen for 14 days gives up its place", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active", { end: 60 * DAY }));
  for (let i = 1; i <= 5; i++) await token(key, pc(i));
  assert.equal((await token(key, pc(6), T0 + 14 * DAY - 1)).status, 409);
  assert.equal((await token(key, pc(6), T0 + 14 * DAY)).status, 200);
});

test("labels are clipped to 40 characters and lose control characters", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active"));
  await token(key, pc(1), T0, `\u0000 ${"é".repeat(50)}\u202e`);
  assert.equal(env.DB.raw.prepare("SELECT label FROM remote_pcs").get().label, "é".repeat(40));
});

test("billing opens Paddle's portal for the license's customer", async () => {
  const { license, key } = await newBuyer();
  assert.equal((await call("POST", "/v1/remote/billing", { key })).body.code, "no_subscription");
  await webhook(sub(license, "active"));
  assert.equal((await call("POST", "/v1/remote/billing", { key })).body.url, "https://customer-portal.paddle.com/x");
  assert.deepEqual(paddleCalls, [
    ["https://sandbox-api.paddle.test/customers/ctm_1/portal-sessions", { subscription_ids: ["sub_1"] }],
  ]);
});

async function adminCookie(ghId) {
  const session = "s".repeat(42) + ghId;
  env.DB.raw
    .prepare("INSERT INTO developers (id, gh_id, gh_login, email, created_at) VALUES (?, ?, 'x', 'x@example.com', 0)")
    .run(`dev${ghId}`, ghId);
  env.DB.raw
    .prepare("INSERT INTO sessions (hash, dev_id, exp) VALUES (?, ?, ?)")
    .run(sha(session), `dev${ghId}`, T0 + DAY);
  return `__Host-roalt_session=${session}`;
}

test("support can replace a leaked key; the old one stops and its PCs are cleared", async () => {
  const { license, key } = await newBuyer();
  await webhook(sub(license, "active"));
  await token(key);
  const rekey = (cookie, body) =>
    call("POST", "/v1/portal/admin/remote/rekey", { body, headers: { cookie, origin: ORIGIN } });
  assert.equal((await rekey(await adminCookie(2), { license })).status, 404);
  const admin = await adminCookie(1);
  assert.equal((await rekey(admin, { license: newLicense() })).status, 404);
  const fresh = (await rekey(admin, { license })).body.key;
  assert.equal(parseRemoteKey(fresh).license, license);
  assert.equal((await token(key)).status, 401);
  assert.equal(env.DB.raw.prepare("SELECT COUNT(*) AS n FROM remote_pcs").get().n, 0);
  assert.equal((await token(fresh)).status, 200);
});

test("the daily cleanup drops old unpaid licenses and unseen PCs only", async () => {
  const unpaid = await newBuyer();
  const paid = await newBuyer();
  await webhook(sub(paid.license, "active"));
  await token(paid.key);
  await cleanup(env, T0 + 13 * DAY);
  assert.equal(env.DB.raw.prepare("SELECT COUNT(*) AS n FROM remote_pcs").get().n, 1);
  await cleanup(env, T0 + 31 * DAY);
  assert.equal(licenseRow(unpaid.license), undefined);
  assert.equal(licenseRow(paid.license).plan, "plus");
  assert.equal(env.DB.raw.prepare("SELECT COUNT(*) AS n FROM remote_pcs").get().n, 0);
});

test("the checkout page sells only to a known license that isn't Plus yet", async () => {
  const { license } = await newBuyer();
  const viaWorker = (path, init) => handle(new Request(`${ORIGIN}${path}`, init), env, { waitUntil() {} }, T0);
  assert.equal(licenseFrom(`#l=${license}`), license);
  assert.equal(licenseFrom(""), null);
  assert.equal(licenseFrom("#l=../../x"), null);
  assert.match((await offerFor(null, viaWorker)).problem, /^Open this page from RoALT/);
  assert.match((await offerFor(newLicense(), viaWorker)).problem, /^Open this page from RoALT/);
  assert.deepEqual((await offerFor(license, viaWorker)).offer, {
    environment: "sandbox",
    token: "test_token",
    price: PRICE,
    eur: 3.99,
    plus: false,
  });
  await webhook(sub(license, "active"));
  assert.match((await offerFor(license, viaWorker)).problem, /already has Remote Plus/);
  assert.match((await offerFor(license, () => Promise.reject(new TypeError("offline")))).problem, /^Can't reach/);
});
