const utf8 = new TextEncoder();

export class Problem extends Error {
  constructor(status, code, headers = {}, extra = {}) {
    super(code);
    this.status = status;
    this.code = code;
    this.headers = headers;
    this.extra = extra;
  }
}

export const fail = (status, code, headers, extra) => {
  throw new Problem(status, code, headers, extra);
};

export const byteLength = (text) => utf8.encode(text).length;

export function b64url(bytes) {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export async function sha256(text) {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", utf8.encode(text)));
}

export const sha256hex = async (text) =>
  Array.from(await sha256(text), (b) => b.toString(16).padStart(2, "0")).join("");

export function json(status, body, headers = {}) {
  return new Response(body === null ? null : JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store", ...headers },
  });
}

export async function readJson(request, max) {
  const text = await request.text();
  if (byteLength(text) > max) fail(413, "too_large");
  try {
    const value = JSON.parse(text);
    if (value && typeof value === "object" && !Array.isArray(value)) return value;
  } catch {}
  fail(400, "bad_request");
}

export function bearer(request) {
  const header = request.headers.get("authorization") ?? "";
  return header.startsWith("Bearer ") ? header.slice(7).trim() : "";
}

export async function paddleApi(env, path, init) {
  let r;
  try {
    r = await fetch(`${env.PADDLE_API}${path}`, {
      ...init,
      headers: {
        authorization: `Bearer ${env.PADDLE_API_KEY}`,
        "content-type": "application/json",
        accept: "application/json",
      },
    });
  } catch {
    fail(503, "paddle_unavailable");
  }
  if (!r.ok) fail(503, "paddle_unavailable");
  return r.json();
}

export async function billingLink(env, customer, subscriptionId) {
  const answer = await paddleApi(env, `/customers/${encodeURIComponent(customer)}/portal-sessions`, {
    method: "POST",
    body: JSON.stringify(subscriptionId ? { subscription_ids: [subscriptionId] } : {}),
  });
  const link = answer?.data?.urls?.general?.overview;
  if (typeof link !== "string" || !link.startsWith("https://")) fail(503, "paddle_unavailable");
  return link;
}
