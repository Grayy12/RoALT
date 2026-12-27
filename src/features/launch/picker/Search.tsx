import { t } from "../../../i18n";
import { Input } from "../../../ui/Field";

export function Search({ value, onChange, find }: { value: string; onChange: (v: string) => void; find?: boolean }) {
  return (
    <Input
      leading="search"
      aria-label={t("accounts.filterLabel")}
      placeholder={t("accounts.filterPlaceholder")}
      autoComplete="off"
      value={value}
      onChange={(e) => onChange(e.target.value)}
      data-find={find || undefined}
    />
  );
}
