import { useState, type ReactNode } from "react";
import { t } from "../../../i18n";
import { IconButton } from "../../../ui/Button";
import { Collapse } from "../../../ui/motion";

export function Option({
  id,
  label,
  hint,
  more,
  children,
  below,
}: {
  id: string;
  label: string;
  hint?: string;
  more?: string;
  children: ReactNode;
  below?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <div id={id} className="play-opt">
      <div className="play-opt-line">
        <div className="play-opt-text">
          <p className="flex items-center gap-1 min-h-7 font-medium">
            {label}
            {more && (
              <IconButton
                icon="info"
                size="sm"
                label={t("settings.moreAbout", { label })}
                aria-expanded={open}
                aria-controls={open ? `${id}-more` : undefined}
                onClick={() => setOpen(!open)}
              />
            )}
          </p>
          {hint && <p className="text-[13px] text-fg-3">{hint}</p>}
        </div>
        <div className="flex flex-wrap items-center gap-2.5">{children}</div>
      </div>
      {more && (
        <Collapse open={open}>
          <p id={`${id}-more`} className="play-opt-more">
            {more}
          </p>
        </Collapse>
      )}
      {below}
    </div>
  );
}
