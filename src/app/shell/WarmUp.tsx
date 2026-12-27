import { Activity, Component, Suspense, useEffect, useMemo, useState, type ReactNode } from "react";
import { debugLog } from "../../api";
import { whenIdle } from "../../ui/idle";
import type { View } from "../navigation";
import { viewChunks } from "./lazyViews";

const WARM_VIEWS: readonly View[] = ["launch", "servers", "monitor", "mods", "discord", "crashes", "debug"];

let warmed = false;

class Quiet extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  componentDidCatch(e: unknown) {
    debugLog("warn", `warm-up render failed: ${e instanceof Error ? (e.stack ?? e.message) : String(e)}`);
  }
  render() {
    return this.state.failed ? null : this.props.children;
  }
}

export function WarmUp({ draw, mods, skip }: { draw: (v: View) => ReactNode; mods: boolean; skip: readonly View[] }) {
  const views = useMemo(() => WARM_VIEWS.filter((v) => (mods || v !== "mods") && !skip.includes(v)), [mods, skip]);
  const [at, setAt] = useState(() => (warmed ? views.length : -1));
  useEffect(() => {
    if (at >= views.length) {
      warmed = true;
      return;
    }
    if (at >= 0) return whenIdle(() => setAt(at + 1), 2000);
    let live = true;
    const stop = whenIdle(
      () =>
        void Promise.all(viewChunks.map((l) => l())).then(
          () => live && setAt(0),
          () => {},
        ),
    );
    return () => {
      live = false;
      stop();
    };
  }, [at, views.length]);
  const v = views[at];
  return v ? (
    <Activity mode="hidden">
      <Quiet key={v}>
        <Suspense fallback={null}>{draw(v)}</Suspense>
      </Quiet>
    </Activity>
  ) : null;
}
