import { createElement, use, type ComponentProps, type ComponentType } from "react";

export const viewChunks: (() => Promise<unknown>)[] = [];
function lazyView<M, C extends ComponentType<any>>(load: () => Promise<M>, pick: (m: M) => C) {
  let view: C | null = null;
  let loading: Promise<void> | null = null;
  const fetchView = () => load().then((m) => void (view = pick(m)));
  const visit = () => (loading ??= fetchView());
  const preload = () =>
    (loading ??= fetchView().catch((e: unknown) => {
      loading = null;
      throw e;
    }));
  viewChunks.push(preload);
  return (props: ComponentProps<C>) => {
    if (!view) use(visit());
    return createElement(view!, props);
  };
}
export const AccountsView = lazyView(
  () => import("../../features/accounts/AccountsView"),
  (m) => m.AccountsView,
);
export const BrowseView = lazyView(
  () => import("../../features/browse/BrowseView"),
  (m) => m.BrowseView,
);
export const DebugView = lazyView(
  () => import("../../features/debug/DebugView"),
  (m) => m.DebugView,
);
export const DiscordView = lazyView(
  () => import("../../features/discord/DiscordView"),
  (m) => m.DiscordView,
);
export const LaunchView = lazyView(
  () => import("../../features/launch/LaunchView"),
  (m) => m.LaunchView,
);
export const ModsView = lazyView(
  () => import("../../features/mods/ModsView"),
  (m) => m.ModsView,
);
export const MonitorView = lazyView(
  () => import("../../features/monitor/MonitorView"),
  (m) => m.MonitorView,
);
export const ServersView = lazyView(
  () => import("../../features/servers/ServersView"),
  (m) => m.ServersView,
);
export const CrashesView = lazyView(
  () => import("../../features/crashes/CrashesView"),
  (m) => m.CrashesView,
);
export const SettingsView = lazyView(
  () => import("../../features/settings/SettingsView"),
  (m) => m.SettingsView,
);
export const SimpleView = lazyView(
  () => import("../../features/simple/SimpleView"),
  (m) => m.SimpleView,
);
