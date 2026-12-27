const LICENSE = /^[0-9A-Za-z]{22}$/;
const FROM_ROALT = "Open this page from RoALT: Settings › Remote › Buy Remote Plus.";
const PROBLEMS = {
  not_found: FROM_ROALT,
  not_for_sale: "Remote Plus is not on sale yet.",
};

export function licenseFrom(hash) {
  const license = new URLSearchParams(hash.replace(/^#/, "")).get("l") ?? "";
  return LICENSE.test(license) ? license : null;
}

export const problemText = (code) => PROBLEMS[code] ?? "Something went wrong. Reload this page and try again.";

export async function offerFor(license, fetchJson = fetch) {
  if (!license) return { problem: FROM_ROALT };
  let r;
  try {
    r = await fetchJson("/v1/remote/checkout", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ license }),
    });
  } catch {
    return { problem: "Can't reach the server. Check your connection and reload this page." };
  }
  const body = await r.json().catch(() => null);
  if (!r.ok || !body) return { problem: problemText(body?.code) };
  if (body.plus) return { problem: "This license already has Remote Plus. You can close this page." };
  return { offer: body };
}

const $ = (id) => document.getElementById(id);

function say(text, error = false) {
  const p = document.createElement("p");
  p.className = error ? "notice error" : "notice";
  p.textContent = text;
  $("status").replaceChildren(p);
}

function sell(license, offer) {
  $("price").textContent = new Intl.NumberFormat("en-IE", { style: "currency", currency: "EUR" }).format(offer.eur);
  $("offer").hidden = false;
  const paddle = window.Paddle;
  if (!paddle) {
    $("buy").disabled = true;
    return say(
      "The checkout from Paddle didn't load. An ad blocker may be stopping it. Allow paddle.com and reload this page.",
      true,
    );
  }
  if (offer.environment === "sandbox") paddle.Environment.set("sandbox");
  paddle.Initialize({
    token: offer.token,
    eventCallback: (event) => {
      if (event.name !== "checkout.completed") return;
      $("offer").hidden = true;
      say("Payment received. Return to RoALT: it turns Remote Plus on within a minute.");
    },
  });
  $("buy").addEventListener("click", () =>
    paddle.Checkout.open({ items: [{ priceId: offer.price, quantity: 1 }], customData: { remote_license: license } }),
  );
}

async function start() {
  const license = licenseFrom(location.hash);
  const { offer, problem } = await offerFor(license);
  if (problem) say(problem, true);
  else sell(license, offer);
}

if (globalThis.document) start();
