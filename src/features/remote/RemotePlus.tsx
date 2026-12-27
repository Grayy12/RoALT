import { useEffect, useRef, useState, type FormEvent } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, asError, type RemotePlusStatus } from "../../api";
import { qk } from "../../data";
import { t } from "../../i18n";
import { Button } from "../../ui/Button";
import { ConfirmDialog, Dialog } from "../../ui/Dialog";
import { Field, Input } from "../../ui/Field";
import { StatusPill, type Tone } from "../../ui/Status";
import { copyText, friendly, toast, toastError } from "../../ui/Toast";
import { ago, formatDate } from "../accounts/shared";

const MONTHLY_PRICE = "€3.99";

type Doing = "buy" | "enter" | "show" | "refresh" | "billing" | "release";

function pill(plus: RemotePlusStatus): { tone: Tone; label: string } | null {
  if (plus.waiting) return { tone: "info", label: t("remote.plus.pillWaiting") };
  if (plus.paid) return { tone: "ok", label: t("remote.plus.pillActive") };
  if (plus.problem) return { tone: "attention", label: t("remote.plus.pillProblem") };
  switch (plus.plan?.tier) {
    case "plus":
    case "grace":
      return { tone: "ok", label: t("remote.plus.pillEveryone") };
    case "free":
      return { tone: "neutral", label: t("remote.plus.pillFree") };
    default:
      return null;
  }
}

function problemText(plus: RemotePlusStatus): string | null {
  switch (plus.problem) {
    case "notPaid":
      return t("remote.plus.notPaid");
    case "invalidKey":
      return t("remote.plus.invalidKey");
    case "pcLimit":
      return t("remote.plus.pcLimit", { n: plus.pcs.length });
    case "unreachable":
      return t("remote.plus.unreachable");
    default:
      return null;
  }
}

function standing({ paid, endsAt, renewsAt, plan }: RemotePlusStatus): string | null {
  if (paid && endsAt) return t("remote.plus.ends", { date: formatDate(endsAt) });
  if (paid && renewsAt) return t("remote.plus.renews", { date: formatDate(renewsAt) });
  if (paid) return t("remote.plus.on");
  if (plan?.tier === "grace" && plan.until) return t("remote.plus.grace", { date: formatDate(plan.until) });
  if (plan?.tier === "plus") return t("remote.plus.everyone");
  return null;
}

export function RemotePlus({ plus, pcId, pcName }: { plus: RemotePlusStatus; pcId: string | null; pcName: string }) {
  const qc = useQueryClient();
  const [doing, setDoing] = useState<Doing | null>(null);
  const [entering, setEntering] = useState(false);
  const [typed, setTyped] = useState("");
  const [refused, setRefused] = useState<string | null>(null);
  const [shownKey, setShownKey] = useState<string | null>(null);
  const [releasing, setReleasing] = useState(false);

  const wasWaiting = useRef(plus.waiting);
  useEffect(() => {
    if (wasWaiting.current && plus.paid) toast(t("remote.plus.turnedOn"));
    wasWaiting.current = plus.waiting;
  }, [plus.waiting, plus.paid]);

  const run = async (what: Doing, work: () => Promise<void>, failed: (e: unknown) => void = toastError) => {
    if (doing) return;
    setDoing(what);
    try {
      await work();
      await qc.invalidateQueries({ queryKey: qk.remote });
    } catch (e) {
      failed(e);
    } finally {
      setDoing(null);
    }
  };

  const enter = (e: FormEvent) => {
    e.preventDefault();
    void run(
      "enter",
      async () => {
        await api.remotePlusEnter(typed.trim());
        setEntering(false);
      },
      (why) => setRefused(friendly(asError(why))),
    );
  };

  const release = (id: string, name: string) =>
    run("release", async () => {
      await api.remotePlusRelease(id);
      setReleasing(false);
      toast(t("remote.plus.released", { name }));
    });

  const openEnter = () => {
    setTyped("");
    setRefused(null);
    setEntering(true);
  };

  const mark = pill(plus);
  const problem = problemText(plus);
  const where = standing(plus);
  const canBuy = !plus.paid && plus.problem !== "pcLimit";

  return (
    <section className="remote-card" aria-labelledby="remote-plus-title">
      <div className="remote-head">
        <h3 id="remote-plus-title" className="remote-plus-title">
          {t("remote.plus.title")}
        </h3>
        {mark && <StatusPill tone={mark.tone} label={mark.label} />}
      </div>

      <div className="remote-plus-text" aria-live="polite">
        {plus.waiting && <p>{t("remote.plus.waiting")}</p>}
        {!plus.waiting && problem && <p>{problem}</p>}
        {where && <p>{where}</p>}
        {canBuy && !plus.waiting && (
          <>
            <p>{t("remote.plus.pitch")}</p>
            <p>{t("remote.plus.price", { price: MONTHLY_PRICE })}</p>
          </>
        )}
      </div>

      {plus.problem === "pcLimit" && (
        <ul className="remote-devices">
          {plus.pcs.map((pc) => (
            <li key={pc.pcId} className="remote-device">
              <div className="remote-device-meta">
                <div className="remote-device-name">
                  <span className="remote-plus-pc" dir="auto" title={pc.label}>
                    {pc.label}
                  </span>
                </div>
                <div className="remote-device-sub">{t("remote.lastSeen", { when: ago(pc.lastSeen) })}</div>
              </div>
              <Button
                size="sm"
                disabled={doing !== null}
                onClick={() => void release(pc.pcId, pc.label)}
                aria-label={t("remote.plus.releaseNamed", { name: pc.label })}
              >
                {t("remote.plus.release")}
              </Button>
            </li>
          ))}
        </ul>
      )}

      <div className="remote-plus-actions">
        {canBuy && (
          <Button
            size="sm"
            variant={plus.waiting ? "secondary" : "primary"}
            busy={doing === "buy"}
            onClick={() => void run("buy", api.remotePlusBuy)}
          >
            {plus.waiting ? t("remote.plus.openAgain") : t("remote.plus.buy")}
          </Button>
        )}
        {plus.hasKey && plus.problem && !plus.waiting && (
          <Button size="sm" busy={doing === "refresh"} onClick={() => void run("refresh", api.remotePlusRefresh)}>
            {t("common.tryAgain")}
          </Button>
        )}
        {!plus.paid && (
          <Button size="sm" onClick={openEnter}>
            {t("remote.plus.enter")}
          </Button>
        )}
        {plus.hasKey && (
          <Button
            size="sm"
            busy={doing === "show"}
            onClick={() => void run("show", async () => setShownKey(await api.remotePlusKey()))}
          >
            {t("remote.plus.show")}
          </Button>
        )}
        {plus.paid && (
          <>
            <Button size="sm" busy={doing === "billing"} onClick={() => void run("billing", api.remotePlusBilling)}>
              {t("remote.plus.billing")}
            </Button>
            {pcId && (
              <Button size="sm" variant="danger" onClick={() => setReleasing(true)}>
                {t("remote.plus.releaseThis")}
              </Button>
            )}
          </>
        )}
      </div>

      <Dialog open={entering} onClose={() => setEntering(false)} title={t("remote.plus.enterTitle")}>
        <form onSubmit={enter}>
          <div className="dlg-body">
            <Field label={t("remote.plus.keyLabel")} hint={t("remote.plus.keyHint")} error={refused}>
              {({ id, describedBy, invalid }) => (
                <Input
                  id={id}
                  aria-describedby={describedBy}
                  invalid={invalid}
                  mono
                  dir="ltr"
                  autoComplete="off"
                  placeholder="rplus_…"
                  value={typed}
                  onChange={(e) => {
                    setTyped(e.target.value);
                    setRefused(null);
                  }}
                />
              )}
            </Field>
          </div>
          <div className="dlg-foot">
            <Button onClick={() => setEntering(false)}>{t("common.cancel")}</Button>
            <Button type="submit" variant="primary" busy={doing === "enter"} disabled={!typed.trim()}>
              {t("remote.plus.use")}
            </Button>
          </div>
        </form>
      </Dialog>

      <Dialog open={shownKey !== null} onClose={() => setShownKey(null)} title={t("remote.plus.showTitle")}>
        <div className="dlg-body remote-plus-text">
          <code className="remote-plus-key" dir="ltr">
            {shownKey}
          </code>
          <p>{t("remote.plus.showText")}</p>
        </div>
        <div className="dlg-foot">
          <Button onClick={() => setShownKey(null)}>{t("common.close")}</Button>
          <Button
            variant="primary"
            data-autofocus
            onClick={() => shownKey && void copyText(shownKey, t("remote.plus.copied"))}
          >
            {t("common.copy")}
          </Button>
        </div>
      </Dialog>

      <ConfirmDialog
        open={releasing}
        onClose={() => setReleasing(false)}
        onConfirm={() => pcId && void release(pcId, pcName)}
        title={t("remote.plus.releaseTitle")}
        text={t("remote.plus.releaseText")}
        confirmLabel={t("remote.plus.releaseThis")}
        busy={doing === "release"}
      />
    </section>
  );
}
