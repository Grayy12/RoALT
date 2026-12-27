import { utf8 } from "./tokens.js";

const ORIGIN = /^(https:\/\/(www\.)?roalt\.dev|https?:\/\/(localhost|127\.0\.0\.1)(:\d{1,5})?)$/;

export class Refusal extends Error {
  constructor(status, code, headers = {}) {
    super(code);
    this.status = status;
    this.code = code;
    this.headers = headers;
  }
}

export const refuse = (status, code, headers) => {
  throw new Refusal(status, code, headers);
};

export function json(status, body, extra = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store", ...extra },
  });
}

export function bearer(request) {
  const header = request.headers.get("authorization") ?? "";
  return header.startsWith("Bearer ") ? header.slice(7) : "";
}

export async function body(request, maxBytes) {
  const text = await request.text();
  if (utf8.encode(text).length > maxBytes) refuse(413, "too_large");
  try {
    const value = JSON.parse(text);
    if (value && typeof value === "object" && !Array.isArray(value)) return value;
  } catch {}
  refuse(400, "bad_request");
}

export function cors(request) {
  const origin = request.headers.get("origin") ?? "";
  return ORIGIN.test(origin) ? { "access-control-allow-origin": origin, vary: "origin" } : { vary: "origin" };
}
