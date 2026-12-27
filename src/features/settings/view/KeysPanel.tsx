import { SettingSection } from "../kit/SettingSection";
import { ShortcutsTable } from "../rows/shortcuts";

export function KeysPanel({ block }: { block?: string }) {
  return (
    <SettingSection sub label="settings.group.ownKeys" block={block}>
      <ShortcutsTable />
    </SettingSection>
  );
}
