export type Args = Record<string, any>;
export type NextHandler = (cmd: string, args: Args) => Promise<unknown>;
export type CommandHandler = (cmd: string, args: Args, next: NextHandler) => Promise<unknown>;

export const fail = (kind: string, message: string) => Promise.reject({ kind, message });
