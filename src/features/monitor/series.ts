export const KEEP = 60;

export type Series = { cpu: number[]; mem: number[] };

export const push = (list: number[], v: number) => [...list, v].slice(-KEEP);
