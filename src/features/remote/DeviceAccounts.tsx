import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, type Group, type RemoteDevice } from "../../api";
import { qk, useGroups } from "../../data";
import { t } from "../../i18n";
import { Chip } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { Segmented } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { toastError } from "../../ui/Toast";

const NAMES_SHOWN = 2;

export type DeviceGroups = number[] | null;

function accountsLabel(value: DeviceGroups, groups: Group[]): string {
  if (!value) return t("remote.scope.all");
  const names = groups.filter((g) => value.includes(g.id)).map((g) => g.name);
  if (names.length === 0) return t("remote.scope.nobody");
  const rest = names.length - NAMES_SHOWN;
  return names.slice(0, NAMES_SHOWN).join(", ") + (rest > 0 ? ` +${rest}` : "");
}

export function AccountsPicker({
  value,
  before,
  free,
  onChange,
}: {
  value: DeviceGroups;
  before: DeviceGroups;
  free: boolean;
  onChange: (next: DeviceGroups) => void;
}) {
  const groups = useGroups().data ?? [];
  const locked = free && !before;
  const hint = locked
    ? "remote.scope.plus"
    : groups.length === 0
      ? "remote.scope.noGroups"
      : free
        ? "remote.scope.tighter"
        : value
          ? "remote.scope.hint"
          : null;
  return (
    <div className="remote-scope">
      {!locked && !free && groups.length > 0 && (
        <Segmented
          label={t("remote.scope.label")}
          value={value ? "some" : "all"}
          options={[
            { value: "all", label: t("remote.scope.all") },
            { value: "some", label: t("remote.scope.some") },
          ]}
          onChange={(v) => onChange(v === "all" ? null : (value ?? before ?? []))}
        />
      )}
      {value && (
        <div role="group" aria-label={t("remote.scope.label")} className="remote-scope-groups">
          {groups.map((g) => {
            const on = value.includes(g.id);
            return (
              <Chip
                key={g.id}
                small
                pressed={on}
                dot={g.color ?? undefined}
                disabled={free && !before?.includes(g.id)}
                onClick={() => onChange(on ? value.filter((id) => id !== g.id) : [...value, g.id])}
              >
                <span className="remote-scope-name">{g.name}</span>
              </Chip>
            );
          })}
        </div>
      )}
      {hint && <p className="remote-scope-hint">{t(hint)}</p>}
    </div>
  );
}

export function DeviceAccounts({ device, free }: { device: RemoteDevice; free: boolean }) {
  const qc = useQueryClient();
  const groups = useGroups().data ?? [];
  const [open, setOpen] = useState(false);
  const [value, setValue] = useState<DeviceGroups>(device.groups);
  const [busy, setBusy] = useState(false);

  const save = async () => {
    setBusy(true);
    try {
      await api.remoteDeviceScope(device.id, value);
      await qc.invalidateQueries({ queryKey: qk.remote });
      setOpen(false);
    } catch (e) {
      toastError(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <Button
        size="sm"
        aria-haspopup="dialog"
        onClick={() => {
          setValue(device.groups);
          setOpen(true);
        }}
      >
        <span className="remote-scope-name">
          {t("remote.scope.button", { names: accountsLabel(device.groups, groups) })}
        </span>
      </Button>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title={t("remote.scope.title", { name: device.label })}
        width={440}
      >
        <div className="dlg-body">
          <AccountsPicker value={value} before={device.groups} free={free} onChange={setValue} />
        </div>
        <div className="dlg-foot">
          <Button size="md" onClick={() => setOpen(false)}>
            {t("common.cancel")}
          </Button>
          <Button size="md" variant="primary" disabled={busy || value?.length === 0} onClick={() => void save()}>
            {t("common.save")}
          </Button>
        </div>
      </Dialog>
    </>
  );
}
