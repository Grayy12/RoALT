import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";

const SCHEMA = readFileSync(new URL("../schema.sql", import.meta.url), "utf8");

export function d1() {
  const db = new DatabaseSync(":memory:");
  db.exec(SCHEMA);
  const statement = (query, params = []) => ({
    bind: (...next) => statement(query, next),
    all: async () => ({ results: db.prepare(query).all(...params) }),
    first: async () => db.prepare(query).get(...params) ?? null,
    run: async () => ({ meta: { changes: Number(db.prepare(query).run(...params).changes) } }),
    exec: () => db.prepare(query).run(...params),
  });
  return {
    raw: db,
    prepare: (query) => statement(query),
    batch: async (statements) => {
      db.exec("BEGIN");
      try {
        const results = statements.map((s) => ({ meta: { changes: Number(s.exec().changes) } }));
        db.exec("COMMIT");
        return results;
      } catch (error) {
        db.exec("ROLLBACK");
        throw error;
      }
    },
  };
}

export function limiter(max) {
  const seen = new Map();
  return {
    limit: async ({ key }) => {
      seen.set(key, (seen.get(key) ?? 0) + 1);
      return { success: seen.get(key) <= max };
    },
  };
}
