import { t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { Icon } from "../../../ui/Icon";

export function Empty({ onAdd }: { onAdd: () => void }) {
  return (
    <div className="enter flex-1 grid place-items-center p-8">
      <div className="empty max-w-sm">
        <span className="num w-12 h-12 text-fg-2">
          <Icon name="accounts" size={20} />
        </span>
        <h2 className="section-title text-fg">{t("accounts.emptyTitle")}</h2>
        <p className="text-pretty">{t("accounts.emptyText")}</p>
        <Button icon="plus" onClick={onAdd}>
          {t("accounts.add.title")}
        </Button>
      </div>
    </div>
  );
}
