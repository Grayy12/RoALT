import { useId, useState } from "react";
import type { AccountPatch, AccountSummary, Group } from "../../../api";
import { groupColor, useUpdateAccount } from "../../../data";
import { t } from "../../../i18n";
import { Chip, Disclosure } from "../../../ui/Bits";
import { Switch } from "../../../ui/controls";
import { Row, Section } from "../DetailSection";

export function Organise({ account: a, groups }: { account: AccountSummary; groups: Group[] }) {
  const update = useUpdateAccount();
  const save = (patch: AccountPatch) => update.mutate({ id: a.id, patch });
  const [alias, setAlias] = useState(a.alias);
  const [notes, setNotes] = useState(a.notes);
  const groupsId = useId();

  const toggleGroup = (gid: number) =>
    save({ groupIds: a.groupIds.includes(gid) ? a.groupIds.filter((x) => x !== gid) : [...a.groupIds, gid] });

  return (
    <Section>
      <label className="flex flex-col gap-1.5">
        <span className="label">{t("accounts.detail.alias")}</span>
        <input
          className="field"
          value={alias}
          placeholder={a.displayName}
          maxLength={64}
          onChange={(e) => setAlias(e.target.value)}
          onBlur={() => alias.trim() !== a.alias && save({ alias: alias.trim() })}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape" && alias !== a.alias) {
              e.stopPropagation();
              setAlias(a.alias);
            }
          }}
        />
      </label>
      <div className="flex flex-col gap-1.5">
        <span className="label" id={groupsId}>
          {t("accounts.groups.title")}
        </span>
        {groups.length === 0 ? (
          <span className="meta">{t("accounts.noGroupsMenu")}</span>
        ) : (
          <div className="flex flex-wrap gap-1.5" role="group" aria-labelledby={groupsId}>
            {groups.map((g) => (
              <Chip
                key={g.id}
                small
                pressed={a.groupIds.includes(g.id)}
                dot={groupColor(g)}
                onClick={() => toggleGroup(g.id)}
              >
                {g.name}
              </Chip>
            ))}
          </div>
        )}
      </div>
      <Row label={t("accounts.detail.favourite")}>
        <Switch
          label={t("accounts.detail.favourite")}
          checked={a.favourite}
          onChange={(favourite) => save({ favourite })}
        />
      </Row>
      <div className="flex flex-col gap-1">
        <Row label={t("accounts.detail.main")}>
          <Switch label={t("accounts.detail.main")} checked={a.main} onChange={(main) => save({ main })} />
        </Row>
        <Disclosure summary={t("settings.moreAbout", { label: t("accounts.detail.main") })}>
          {t("accounts.detail.mainHint")}
        </Disclosure>
      </div>
      <label className="flex flex-col gap-1.5">
        <span className="label">{t("accounts.detail.notes")}</span>
        <textarea
          className="field"
          rows={3}
          value={notes}
          maxLength={2000}
          onChange={(e) => setNotes(e.target.value)}
          onBlur={() => notes !== a.notes && save({ notes })}
        />
      </label>
    </Section>
  );
}
