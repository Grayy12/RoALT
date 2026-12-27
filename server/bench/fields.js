export const isInt = (v, lo, hi) => Number.isInteger(v) && v >= lo && v <= hi;
export const isNum = (v, lo, hi) => typeof v === "number" && Number.isFinite(v) && v >= lo && v <= hi;
export const isText = (v, max) => typeof v === "string" && v.length > 0 && v.length <= max;
export const orNull = (v) => (typeof v === "number" && Number.isFinite(v) ? v : null);
