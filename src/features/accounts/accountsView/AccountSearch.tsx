import { useRef } from "react";
import { t } from "../../../i18n";
import { Kbd } from "../../../ui/Bits";
import { IconButton } from "../../../ui/Button";
import { Input } from "../../../ui/Field";
import { Swap } from "../../../ui/motion";

export function AccountSearch({ q, setQ }: { q: string; setQ: (q: string) => void }) {
  const filterInput = useRef<HTMLInputElement>(null);
  return (
    <div className="acc-search relative flex-[1_1_220px] min-w-[200px] max-w-[320px] flex">
      <Input
        ref={filterInput}
        id="account-filter"
        data-find
        leading="search"
        aria-label={t("accounts.filterLabel")}
        placeholder={t("accounts.filterPlaceholder")}
        value={q}
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && q) {
            e.stopPropagation();
            setQ("");
          }
        }}
      />
      <span className="absolute inset-y-0 end-1.5 grid place-items-center">
        <Swap k={q ? "clear" : "keys"} variant="blur">
          {q ? (
            <IconButton
              icon="x"
              size="sm"
              label={t("accounts.clearSearch")}
              onClick={() => {
                setQ("");
                filterInput.current?.focus();
              }}
            />
          ) : (
            <span aria-hidden="true" className="acc-keys pe-1">
              <Kbd keys="Ctrl+F" />
            </span>
          )}
        </Swap>
      </span>
    </div>
  );
}
