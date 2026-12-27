export function whenIdle(run: () => void, timeout?: number, fallbackMs = timeout ?? 1000) {
  if (!("requestIdleCallback" in window)) {
    const timer = setTimeout(run, fallbackMs);
    return () => clearTimeout(timer);
  }
  const idle = requestIdleCallback(run, { timeout });
  return () => cancelIdleCallback(idle);
}
