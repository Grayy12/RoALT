import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import type { Settings } from "../../../api";
import type { Look } from "../../../bindings/Look";
import {
  ADVANCED,
  BUILTINS,
  builtinOf,
  lookTokens,
  PARTS,
  partLabel,
  readShared,
  type Builtin,
  type Part,
  type Shared,
} from "../../../app/look";
import { qk } from "../../../data";
import { t } from "../../../i18n";
import { Disclosure } from "../../../ui/Bits";
import { Button, IconButton } from "../../../ui/Button";
import { Segmented } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { PasteCodeDialog } from "../../../ui/PasteCodeDialog";
import { fromCode, toCode } from "../../../ui/shareCode";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

function ThemePicker() {
  const { ctx, write } = useRow();
  const s = ctx.s;
  const pick = (theme: Settings["theme"]) => {
    if (theme === s.theme) return;
    const fresh = theme === "custom" && !Object.keys(s.look.colors).length;
    const base = document.documentElement.dataset.theme === "light" ? "light" : "dark";
    void write(fresh ? { theme, look: { base, colors: {} } } : { theme });
  };
  return (
    <Segmented
      label={t("settings.theme")}
      value={s.theme}
      onChange={pick}
      options={[
        { value: "dark" as const, label: t("settings.themeDark") },
        { value: "light" as const, label: t("settings.themeLight") },
        { value: "system" as const, label: t("settings.themeSystem") },
        { value: "custom" as const, label: t("settings.themeCustom") },
      ]}
    />
  );
}

export function ThemeRow() {
  return (
    <SettingRow id="theme">
      <ThemePicker />
    </SettingRow>
  );
}

const ownLook = (s: Settings) => s.theme === "custom" && Object.keys(s.look.colors).length > 0 && !builtinOf(s.look);

function useReplace() {
  const { ctx } = useRow();
  const [pending, setPending] = useState<(() => void) | null>(null);
  const replace = (apply: () => void) => (ownLook(ctx.s) ? setPending(() => apply) : apply());
  const dialog = (
    <ConfirmDialog
      open={!!pending}
      onClose={() => setPending(null)}
      onConfirm={() => {
        pending?.();
        setPending(null);
      }}
      title={t("look.replaceTitle")}
      text={t("look.replaceText")}
      confirmLabel={t("look.replace")}
      safe
    />
  );
  return { replace, dialog };
}

const patchOf = (x: { look: Look; accent: string; corners: number }) => ({
  theme: "custom" as const,
  look: x.look,
  accent: x.accent,
  corners: x.corners,
});

function ThemeChips() {
  const { ctx, write } = useRow();
  const { replace, dialog } = useReplace();
  const current = ctx.s.theme === "custom" ? builtinOf(ctx.s.look) : null;
  const use = (b: Builtin) => replace(() => void write(patchOf(b)));
  return (
    <div role="group" aria-label={t("look.themes")} className="flex flex-wrap justify-end gap-1.5">
      {BUILTINS.map((b) => (
        <button key={b.id} type="button" className="chip" aria-pressed={current?.id === b.id} onClick={() => use(b)}>
          <span aria-hidden="true" className="look-dots">
            {[b.look.colors.ground, b.look.colors.fg, b.accent].map((c, i) => (
              <i key={i} style={{ background: c }} />
            ))}
          </span>
          {t(b.label)}
        </button>
      ))}
      {dialog}
    </div>
  );
}

export function ThemesRow() {
  return (
    <SettingRow id="themes">
      <ThemeChips />
    </SettingRow>
  );
}

function PartSwatch({
  id,
  value,
  picked,
  onPick,
  onReset,
}: {
  id: Part;
  value: string;
  picked: boolean;
  onPick: (id: Part, colour: string) => void;
  onReset: (id: Part) => void;
}) {
  const name = t(partLabel(id));
  return (
    <div className="look-part">
      <label className="swatch set-custom look-swatch" style={{ background: value }}>
        <span className="sr-only">{name}</span>
        <input type="color" value={value} onChange={(e) => onPick(id, e.target.value)} />
      </label>
      <span className="look-name">{name}</span>
      {picked && (
        <IconButton icon="refresh" size="sm" label={t("look.resetPart", { part: name })} onClick={() => onReset(id)} />
      )}
    </div>
  );
}

const SAVE_AFTER_MS = 300;

function LookEditor() {
  const { ctx, write } = useRow();
  const qc = useQueryClient();
  const look = ctx.s.look;
  const shown = lookTokens(look).colors;
  const pending = useRef(0);
  const save = (next: Look) => {
    clearTimeout(pending.current);
    void write({ look: next });
  };
  const pick = (id: Part, c: string) => {
    const colour = c.toLowerCase();
    const without = { ...look.colors };
    delete without[id];
    const colors =
      lookTokens({ ...look, colors: without }).colors[id] === colour ? without : { ...without, [id]: colour };
    const next = { ...look, colors };
    qc.setQueryData<Settings>(qk.settings, (s) => (s ? { ...s, look: next } : s));
    clearTimeout(pending.current);
    pending.current = window.setTimeout(() => void write({ look: next }), SAVE_AFTER_MS);
  };
  const onReset = (id: Part) => {
    const colors = { ...look.colors };
    delete colors[id];
    save({ ...look, colors });
  };
  const swatch = (id: Part) => (
    <PartSwatch
      key={id}
      id={id}
      value={look.colors[id] ?? shown[id]}
      picked={id in look.colors}
      onPick={pick}
      onReset={onReset}
    />
  );
  return (
    <div className="look-editor">
      <div className="look-parts">{PARTS.map(swatch)}</div>
      <Disclosure summary={t("look.advanced")} className="look-advanced">
        <div className="look-parts">{ADVANCED.map(swatch)}</div>
      </Disclosure>
      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          label={t("look.base")}
          value={look.base}
          onChange={(base) => save({ ...look, base })}
          options={[
            { value: "dark" as const, label: t("settings.themeDark") },
            { value: "light" as const, label: t("settings.themeLight") },
          ]}
        />
        <Button
          size="md"
          variant="ghost"
          icon="refresh"
          disabled={!Object.keys(look.colors).length}
          onClick={() => save({ ...look, colors: {} })}
        >
          {t("look.resetAll")}
        </Button>
      </div>
    </div>
  );
}

export function LookRow() {
  return <SettingRow id="look" below={<LookEditor />} />;
}

const THEME_CODE = "RoALT-THEME:";
function LookShare() {
  const { ctx, write, setResult, fail } = useRow();
  const { replace, dialog } = useReplace();
  const [pasting, setPasting] = useState(false);
  const s = ctx.s;
  const copy = () => {
    const shared: Shared = { v: 1, base: s.look.base, colors: s.look.colors, accent: s.accent, corners: s.corners };
    writeText(toCode(THEME_CODE, JSON.stringify(shared))).then(() => setResult(t("look.codeCopied")), fail);
  };
  return (
    <span className="flex flex-wrap justify-end gap-2">
      <Button size="md" onClick={copy}>
        {t("look.copyCode")}
      </Button>
      <Button size="md" aria-haspopup="dialog" onClick={() => setPasting(true)}>
        {t("look.pasteCode")}
      </Button>
      <PasteTheme
        open={pasting}
        onClose={() => setPasting(false)}
        onTheme={(x) => {
          setPasting(false);
          replace(
            () =>
              void write(patchOf({ look: { base: x.base, colors: x.colors }, accent: x.accent, corners: x.corners })),
          );
        }}
      />
      {dialog}
    </span>
  );
}

export function LookShareRow() {
  return (
    <SettingRow id="lookShare">
      <LookShare />
    </SettingRow>
  );
}

function PasteTheme({ open, onClose, onTheme }: { open: boolean; onClose: () => void; onTheme: (x: Shared) => void }) {
  const use = (code: string) => {
    const json = fromCode(THEME_CODE, code);
    const theme = json === null ? null : readShared(json);
    if (!theme) return t("look.badCode");
    onTheme(theme);
    return null;
  };
  return (
    <PasteCodeDialog
      open={open}
      onClose={onClose}
      title={t("look.pasteTitle")}
      label={t("look.pasteLabel")}
      submit={t("look.apply")}
      prefix={THEME_CODE}
      use={use}
    />
  );
}
