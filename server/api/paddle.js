const DAY = 86_400_000;
const PAST_DUE_GRACE_MS = 7 * DAY;
const SIGNATURE_TOLERANCE_S = 5;
const ACTIVE = new Set(["active", "trialing"]);
const ENDING = new Set(["canceled", "paused"]);
export const LIVE_SUBSCRIPTION = ["active", "trialing", "past_due", "paused"];
const utf8 = new TextEncoder();

const hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");

export function equalText(a, b) {
  const x = utf8.encode(a);
  const y = utf8.encode(b);
  if (x.length !== y.length) return false;
  let diff = 0;
  for (let i = 0; i < x.length; i++) diff |= x[i] ^ y[i];
  return diff === 0;
}

export async function hmacHex(secret, text) {
  const key = await crypto.subtle.importKey("raw", utf8.encode(secret), { name: "HMAC", hash: "SHA-256" }, false, [
    "sign",
  ]);
  return hex(new Uint8Array(await crypto.subtle.sign("HMAC", key, utf8.encode(text))));
}

export async function signatureOk(secret, header, raw, now) {
  if (!secret || !header) return false;
  const fields = header.split(";").map((part) => part.split("="));
  const ts = fields.find(([k]) => k === "ts")?.[1];
  const sent = fields.filter(([k, v]) => k === "h1" && v).map(([, v]) => v);
  if (!/^\d{1,12}$/.test(ts ?? "") || !sent.length) return false;
  if (Math.abs(now / 1000 - Number(ts)) > SIGNATURE_TOLERANCE_S) return false;
  const mac = await hmacHex(secret, `${ts}:${raw}`);
  return sent.some((h) => equalText(h, mac));
}

export function tierOf(plans, priceId) {
  return (
    Object.keys(plans).find((name) => name !== "free" && plans[name].price && plans[name].price === priceId) ?? null
  );
}

export function effectivePlan(dev, now) {
  return dev.plan !== "free" && (dev.plan_until === null || now < dev.plan_until) ? dev.plan : "free";
}

const RANK = { active: 3, trialing: 3, past_due: 2, paused: 1, canceled: 0 };

function planFor(sub, tier) {
  if (ACTIVE.has(sub.status)) return { plan: tier, until: null };
  if (sub.status === "past_due") return { plan: tier, until: sub.past_due_since + PAST_DUE_GRACE_MS };
  if (ENDING.has(sub.status)) return { plan: tier, until: sub.period_end ?? sub.occurred_at };
  return { plan: "free", until: null };
}

function bestPlan(tierOfPrice, subs) {
  const best = subs.toSorted(
    (a, b) => (RANK[b.status] ?? -1) - (RANK[a.status] ?? -1) || b.occurred_at - a.occurred_at,
  )[0];
  const tier = best && tierOfPrice(best.price_id);
  return tier ? planFor(best, tier) : { plan: "free", until: null };
}

async function developerFor(db, data, subId) {
  const claimed = data.custom_data?.developer_id;
  if (typeof claimed === "string") {
    const row = await db.prepare("SELECT id FROM developers WHERE id = ?").bind(claimed).first();
    if (row) return row.id;
  }
  if (data.customer_id) {
    const row = await db.prepare("SELECT id FROM developers WHERE paddle_customer = ?").bind(data.customer_id).first();
    if (row) return row.id;
  }
  if (subId) {
    const row = await db.prepare("SELECT dev_id FROM subscriptions WHERE paddle_sub = ?").bind(subId).first();
    if (row) return row.dev_id;
  }
  return null;
}

const time = (iso) => {
  const t = Date.parse(iso ?? "");
  return Number.isFinite(t) ? t : null;
};

const pastDueSince = (status, stored, occurredAt) =>
  status !== "past_due" ? null : stored?.status === "past_due" ? stored.past_due_since : occurredAt;

const takesMoneyBack = (data) =>
  data.status === "approved" && (data.action === "chargeback" || (data.action === "refund" && data.type === "full"));

async function remoteLicenseFor(db, data, subId) {
  const claimed = data.custom_data?.remote_license;
  if (typeof claimed === "string") {
    const row = await db.prepare("SELECT id FROM remote_licenses WHERE id = ?").bind(claimed).first();
    return { id: row?.id ?? null };
  }
  const sub =
    subId && (await db.prepare("SELECT license_id FROM remote_subs WHERE paddle_sub = ?").bind(subId).first());
  return sub ? { id: sub.license_id } : null;
}

const remoteTier = (env, priceId) => (priceId && priceId === env.REMOTE_PLUS.month_price ? "plus" : null);
const unrefunded = (sub) => sub.refunded_until === null || sub.period_end > sub.refunded_until;

function remotePlanWrite(env, license, subs, customer, now) {
  const { plan, until } = bestPlan((id) => remoteTier(env, id), subs.filter(unrefunded));
  return env.DB.prepare(
    "UPDATE remote_licenses SET plan = ?1, plan_until = ?2, paddle_customer = COALESCE(?3, paddle_customer), paid_at = CASE WHEN ?1 = 'plus' THEN COALESCE(paid_at, ?4) ELSE paid_at END WHERE id = ?5",
  ).bind(plan, until, customer, now, license);
}

async function remoteWrites(env, license, type, data, occurredAt, now, orphan) {
  const db = env.DB;
  const subs = (await db.prepare("SELECT * FROM remote_subs WHERE license_id = ?").bind(license).all()).results;
  if (type.startsWith("subscription.")) {
    const priceId = data.items?.[0]?.price?.id ?? "";
    if (!remoteTier(env, priceId)) return orphan("unknown_price");
    const stored = subs.find((s) => s.paddle_sub === data.id);
    if (stored && stored.occurred_at > occurredAt) return [];
    const row = {
      paddle_sub: data.id,
      status: data.status,
      price_id: priceId,
      period_end: time(data.current_billing_period?.ends_at),
      ends_at: ["cancel", "pause"].includes(data.scheduled_change?.action)
        ? time(data.scheduled_change.effective_at)
        : null,
      occurred_at: occurredAt,
      past_due_since: pastDueSince(data.status, stored, occurredAt),
      refunded_until: stored?.refunded_until ?? null,
    };
    return [
      db
        .prepare(
          "INSERT INTO remote_subs (paddle_sub, license_id, status, price_id, period_end, ends_at, occurred_at, past_due_since, refunded_until) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (paddle_sub) DO UPDATE SET status = excluded.status, price_id = excluded.price_id, period_end = excluded.period_end, ends_at = excluded.ends_at, occurred_at = excluded.occurred_at, past_due_since = excluded.past_due_since",
        )
        .bind(
          row.paddle_sub,
          license,
          row.status,
          row.price_id,
          row.period_end,
          row.ends_at,
          row.occurred_at,
          row.past_due_since,
          row.refunded_until,
        ),
      remotePlanWrite(env, license, [...subs.filter((s) => s !== stored), row], data.customer_id ?? null, now),
    ];
  }
  if (type.startsWith("adjustment.") && takesMoneyBack(data)) {
    const refunded = subs.find((s) => s.paddle_sub === data.subscription_id);
    if (!refunded) return orphan("unknown_subscription");
    const until = refunded.period_end ?? occurredAt;
    return [
      db.prepare("UPDATE remote_subs SET refunded_until = ? WHERE paddle_sub = ?").bind(until, refunded.paddle_sub),
      remotePlanWrite(
        env,
        license,
        subs.map((s) => (s === refunded ? { ...s, refunded_until: until } : s)),
        null,
        now,
      ),
    ];
  }
  return [];
}

export async function applyEvent(env, event, now) {
  const db = env.DB;
  const id = event.event_id;
  if (await db.prepare("SELECT 1 AS seen FROM paddle_events WHERE event_id = ?").bind(id).first()) return "duplicate";
  const occurredAt = time(event.occurred_at) ?? now;
  const data = event.data ?? {};
  const type = String(event.event_type ?? "");
  const writes = [db.prepare("INSERT INTO paddle_events (event_id, received_at) VALUES (?, ?)").bind(id, now)];
  const orphanWrite = (reason) =>
    db
      .prepare(
        "INSERT OR IGNORE INTO paddle_orphans (event_id, type, reason, customer, occurred_at) VALUES (?, ?, ?, ?, ?)",
      )
      .bind(id, type, reason, data.customer_id ?? null, occurredAt);
  const orphan = (reason) => writes.push(orphanWrite(reason));

  const remote = await remoteLicenseFor(db, data, type.startsWith("subscription.") ? data.id : data.subscription_id);
  if (remote) {
    if (remote.id)
      writes.push(
        ...(await remoteWrites(env, remote.id, type, data, occurredAt, now, (reason) => [orphanWrite(reason)])),
      );
    else orphan("unknown_license");
  } else if (type.startsWith("subscription.")) {
    const devId = await developerFor(db, data, data.id);
    const priceId = data.items?.[0]?.price?.id ?? "";
    if (!devId) orphan("unknown_developer");
    else if (!tierOf(env.PLANS, priceId)) orphan("unknown_price");
    else {
      const subs = (await db.prepare("SELECT * FROM subscriptions WHERE dev_id = ?").bind(devId).all()).results;
      const stored = subs.find((s) => s.paddle_sub === data.id);
      if (!stored || stored.occurred_at <= occurredAt) {
        const row = {
          paddle_sub: data.id,
          dev_id: devId,
          status: data.status,
          price_id: priceId,
          period_end: time(data.current_billing_period?.ends_at),
          occurred_at: occurredAt,
          past_due_since: pastDueSince(data.status, stored, occurredAt),
        };
        const { plan, until } = bestPlan(
          (id) => tierOf(env.PLANS, id),
          [...subs.filter((s) => s.paddle_sub !== data.id), row],
        );
        writes.push(
          db
            .prepare(
              "INSERT INTO subscriptions (paddle_sub, dev_id, status, price_id, period_end, occurred_at, past_due_since) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT (paddle_sub) DO UPDATE SET status = excluded.status, price_id = excluded.price_id, period_end = excluded.period_end, occurred_at = excluded.occurred_at, past_due_since = excluded.past_due_since",
            )
            .bind(row.paddle_sub, devId, row.status, priceId, row.period_end, occurredAt, row.past_due_since),
          db
            .prepare(
              "UPDATE developers SET plan = ?, plan_until = ?, paddle_customer = COALESCE(paddle_customer, ?) WHERE id = ?",
            )
            .bind(plan, until, data.customer_id ?? null, devId),
        );
      }
    }
  } else if (type === "transaction.completed") {
    const devId = await developerFor(db, data, data.subscription_id);
    if (!devId) orphan("unknown_developer");
    else if (data.customer_id)
      writes.push(
        db
          .prepare("UPDATE developers SET paddle_customer = COALESCE(paddle_customer, ?) WHERE id = ?")
          .bind(data.customer_id, devId),
      );
  } else if (type.startsWith("adjustment.")) {
    if (takesMoneyBack(data)) {
      const devId = await developerFor(db, data, data.subscription_id);
      if (!devId) orphan("unknown_developer");
      else writes.push(db.prepare("UPDATE developers SET plan = 'free', plan_until = NULL WHERE id = ?").bind(devId));
    }
  }

  await db.batch(writes);
  return "applied";
}
