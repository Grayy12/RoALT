import { createHash, generateKeyPairSync } from "node:crypto";

const { privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
const { kty, crv, x, y, d } = privateKey.export({ format: "jwk" });
const kid = createHash("sha256")
  .update(x + y)
  .digest("hex")
  .slice(0, 8);
const point = Buffer.concat([Buffer.from([4]), Buffer.from(x, "base64url"), Buffer.from(y, "base64url")]).toString(
  "base64url",
);

console.log(JSON.stringify({ kty, crv, x, y, d, kid }));
console.error(`RELAY_PLUS_PUBLIC_KEYS=${kid}:${point}`);
