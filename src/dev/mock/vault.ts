import type { VaultMode } from "../../api";
import { fail } from "./commandHandler";

export const vault = { mode: "master" as VaultMode, locked: false, password: "password", recovery: "ABC-DEF-234" };
export const normalCode = (s: string) => s.replace(/[-\s]/g, "").toUpperCase();
export function fakeRecoveryCode() {
  const pick = () => "23456789ABCDEFGHJKMNPQRSTUVWXYZ"[Math.floor(Math.random() * 31)];
  return Array.from({ length: 3 }, () => pick() + pick() + pick()).join("-");
}

export function reauth(password?: string) {
  if (vault.mode === "master" && password !== vault.password) return fail("wrongPassword", "Wrong password.");
  return Promise.resolve();
}
