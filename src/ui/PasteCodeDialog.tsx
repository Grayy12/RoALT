import { useState, type FormEvent } from "react";
import { t } from "../i18n";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field } from "./Field";

export function PasteCodeDialog({
  open,
  onClose,
  title,
  label,
  submit,
  prefix,
  use,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  label: string;
  submit: string;
  prefix: string;
  use: (code: string) => string | null | Promise<string | null>;
}) {
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [wasOpen, setWasOpen] = useState(open);
  if (wasOpen !== open) {
    setWasOpen(open);
    if (!open) {
      setCode("");
      setError(null);
    }
  }

  async function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(await use(code));
    setBusy(false);
  }

  return (
    <Dialog open={open} onClose={onClose} title={title}>
      <form onSubmit={onSubmit}>
        <div className="dlg-body">
          <Field label={label} error={error}>
            {({ id, describedBy, invalid }) => (
              <textarea
                id={id}
                className="field mono text-xs"
                rows={4}
                value={code}
                onChange={(e) => {
                  setCode(e.target.value);
                  setError(null);
                }}
                autoComplete="off"
                autoCorrect="off"
                autoCapitalize="off"
                spellCheck={false}
                placeholder={`${prefix}…`}
                aria-invalid={invalid || undefined}
                aria-describedby={describedBy}
              />
            )}
          </Field>
        </div>
        <div className="dlg-foot">
          <Button size="md" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            size="md"
            type="submit"
            variant="primary"
            busy={busy}
            disabled={!code.trim()}
            aria-disabled={busy || undefined}
          >
            {submit}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
