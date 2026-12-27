import { useScopeCtx } from "../kit/SettingRow";
import { SettingSection } from "../kit/SettingSection";
import { entry, shown } from "../registry";
import { LinkRow } from "./LinkRow";

export function GoalLinks({ start, links }: { start: boolean; links: readonly string[] }) {
  const ctx = useScopeCtx();
  const visible = links.filter((id) => shown(entry(id), ctx));
  if (!visible.length) return null;
  return (
    <SettingSection sub label={start ? "settings.goals.elsewhere" : "settings.goals.where"}>
      {visible.map((id) => (
        <div key={id} className="set-wrap">
          <LinkRow row={entry(id)} />
        </div>
      ))}
    </SettingSection>
  );
}
