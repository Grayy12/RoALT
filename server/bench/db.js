export async function all(db, query, ...params) {
  return (
    await db
      .prepare(query)
      .bind(...params)
      .all()
  ).results;
}

export async function first(db, query, ...params) {
  return db
    .prepare(query)
    .bind(...params)
    .first();
}

export async function run(db, query, ...params) {
  return db
    .prepare(query)
    .bind(...params)
    .run();
}
