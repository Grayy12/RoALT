import { startTransition, useLayoutEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { prefetchView } from "../../data";
import type { SettingsArea } from "../../features/settings/areas";
import { markViewEntering, motionPreference, pourFromLastPress } from "../../ui/motion";
import type { View } from "../navigation";
import { focusIn } from "./focusIn";

const VIEW_ORDER: readonly View[] = [
  "dashboard",
  "accounts",
  "launch",
  "browse",
  "servers",
  "monitor",
  "mods",
  "discord",
  "crashes",
  "debug",
  "settings",
];
const MAX_KEPT_VIEWS = 6;

const motionIsOff = () => motionPreference() === "off";

export function useViews() {
  const qc = useQueryClient();
  const [view, setView] = useState<View>("dashboard");
  const [keptViews, setKeptViews] = useState<View[]>(["dashboard"]);
  const lruViews = useRef<View[]>(["dashboard"]);
  const stageRef = useRef<HTMLDivElement>(null);
  const scrollMem = useRef(new Map<View, number[]>());
  const [still, setStill] = useState(motionIsOff);
  const [area, setArea] = useState<SettingsArea | null>(null);
  const focusNext = useRef<{ view: View; to: string } | null>(null);
  const wanted = useRef<View>(view);

  const go = (next: View, opts: { focus?: string } = {}) => {
    if (next === view && next === wanted.current) {
      if (opts.focus) focusIn(opts.focus);
      return;
    }
    focusNext.current = opts.focus ? { view: next, to: opts.focus } : null;
    if (next === wanted.current) return;
    const curStage = stageRef.current;
    if (curStage && view !== "browse") {
      const tops = [...curStage.querySelectorAll<HTMLElement>("main, .scroll")]
        .filter((el) => el.getClientRects().length > 0)
        .map((el) => el.scrollTop);
      scrollMem.current.set(view, tops);
    }
    wanted.current = next;
    markViewEntering();
    prefetchView(qc, next);
    pourFromLastPress();
    const off = motionIsOff();
    startTransition(() => {
      setView(next);
      if (next !== "browse") {
        const lru = [...lruViews.current.filter((v) => v !== next), next];
        const trimmed = lru.length > MAX_KEPT_VIEWS ? lru.slice(lru.length - MAX_KEPT_VIEWS) : lru;
        lruViews.current = trimmed;
        const stable = VIEW_ORDER.filter((v) => trimmed.includes(v));
        setKeptViews((prev) =>
          prev.length === stable.length && prev.every((v, i) => v === stable[i]) ? prev : stable,
        );
      }
      setStill(off);
      if (next !== "settings") setArea(null);
    });
  };

  useLayoutEffect(() => {
    const curStage = stageRef.current;
    const saved = scrollMem.current.get(view);
    if (curStage && saved?.length) {
      const visible = [...curStage.querySelectorAll<HTMLElement>("main, .scroll")].filter(
        (el) => el.getClientRects().length > 0,
      );
      visible.forEach((el, i) => {
        if (i < saved.length) el.scrollTop = saved[i]!;
      });
    }
    const next = focusNext.current;
    if (next?.view !== view) return;
    focusNext.current = null;
    focusIn(next.to);
  }, [view]);

  const openArea = (a: SettingsArea) => {
    setArea(a);
    go("settings");
  };

  return { view, keptViews, stageRef, still, area, go, openArea };
}
