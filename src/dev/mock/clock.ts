export const MIN = 60_000;
export const DAY = 86_400_000;
export const now = Date.now();
export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
