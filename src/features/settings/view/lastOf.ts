export function lastOf<T>(items: T[], ok: (item: T) => boolean) {
  for (let i = items.length - 1; i >= 0; i--) if (ok(items[i])) return items[i];
}
