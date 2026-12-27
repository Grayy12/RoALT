import { useLayoutEffect, useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, type AccountInfo, type AccountSummary } from "../../../api";
import { qk, useSettings } from "../../../data";
import { fmtDate, fmtList, t, type Key } from "../../../i18n";
import { Skeleton } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { Morph } from "../../../ui/motion";
import { num, StatGrid, type Stat } from "../../../ui/StatGrid";
import { Limiteds } from "../Limiteds";
import { accountAge, ago, formatDate } from "../shared";
import { Checkup } from "./Checkup";

export function RobloxDetails({
  account: a,
  d,
  loading,
  failed,
  fetching,
}: {
  account: AccountSummary;
  d?: AccountInfo;
  loading: boolean;
  failed: boolean;
  fetching: boolean;
}) {
  const qc = useQueryClient();
  const refresh = useMutation({
    mutationFn: () => api.accountInfo(a.id, true),
    onSuccess: (fresh) => {
      qc.setQueryData(qk.info(a.id), fresh);
      qc.invalidateQueries({ queryKey: qk.headshots });
    },
  });
  return (
    <div className="flex flex-col gap-4 pt-2">
      <div className="flex items-center justify-between gap-2">
        <span className="meta">
          {d
            ? t("accounts.detail.updated", { when: ago(d.fetchedAt) })
            : failed
              ? t("accounts.detail.notLoaded")
              : t("common.loading")}
        </span>
        <Button
          size="sm"
          variant="ghost"
          icon="refresh"
          busy={refresh.isPending || fetching}
          onClick={() => !refresh.isPending && refresh.mutate()}
        >
          {t("accounts.detail.refresh")}
        </Button>
      </div>
      {d && d.unavailable.length > 0 && (
        <p className="meta">{t("accounts.detail.unavailable", { parts: fmtList(d.unavailable.map(partName)) })}</p>
      )}
      {d ? <Info d={d} /> : loading && <InfoSkeleton />}
      {d && !a.main && (
        <div className="flex flex-col gap-1.5">
          <span className="label text-fg-2">{t("accounts.checkup.title")}</span>
          <Checkup account={a} d={d} />
        </div>
      )}
      <Limiteds account={a} />
      <p className="meta">{t("accounts.detail.addedOn", { date: formatDate(a.createdAt) })}</p>
    </div>
  );
}

function Info({ d }: { d: AccountInfo }) {
  const streamer = useSettings().data?.streamerMode ?? false;
  const joined = d.created ? new Date(d.created) : null;
  const when = joined && !Number.isNaN(joined.getTime()) ? joined : null;
  const stats: Stat[] = [
    num("accounts.detail.robux", d.robux),
    num("accounts.detail.friends", d.friends),
    num("accounts.detail.followers", d.followers),
    num("accounts.detail.following", d.following),
    [
      "accounts.detail.joined",
      when ? fmtDate(when, { month: "short", year: "numeric" }) : null,
      when ? fmtDate(when, { dateStyle: "long" }) : undefined,
    ],
    ["accounts.detail.age", d.created ? accountAge(d.created) : null],
  ];
  const b = badges(d);
  return (
    <>
      {b.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {b.map((x) => (
            <span key={x.label} className="tag" style={x.tone ? { color: TONE[x.tone] } : undefined}>
              {x.label}
            </span>
          ))}
        </div>
      )}
      <StatGrid stats={stats} privates={streamer ? ["accounts.detail.robux"] : []} />
      {d.description.trim() && <About text={d.description} />}
    </>
  );
}

const TONE = { on: "var(--fg)", warn: "var(--attention)" } as const;
type Badge = { label: string; tone?: keyof typeof TONE };

function badges(d: AccountInfo): Badge[] {
  const out: Badge[] = [];
  if (d.isBanned) out.push({ label: t("accounts.badge.banned"), tone: "warn" });
  if (d.subscription === "plus") out.push({ label: t("accounts.badge.plus"), tone: "on" });
  if (d.subscription === "premium") out.push({ label: t("accounts.badge.premium"), tone: "on" });
  if (d.verifiedBadge) out.push({ label: t("accounts.badge.verified"), tone: "on" });
  if (d.ageChecked !== null)
    out.push(
      d.ageChecked
        ? { label: t("accounts.badge.ageChecked"), tone: "on" }
        : { label: t("accounts.badge.ageNotChecked") },
    );
  return out;
}

function About({ text }: { text: string }) {
  const p = useRef<HTMLParagraphElement>(null);
  const [cut, setCut] = useState(false);
  const [more, setMore] = useState(false);
  useLayoutEffect(() => {
    const el = p.current;
    if (el) setCut(el.scrollHeight > el.clientHeight + 1);
  }, [text]);
  return (
    <div className="flex flex-col gap-1.5">
      <span className="label text-fg-2">{t("accounts.detail.about")}</span>
      <Morph axis="height">
        <p ref={p} className={`whitespace-pre-line break-words text-fg selectable ${more ? "" : "line-clamp-3"}`}>
          {text}
        </p>
      </Morph>
      {cut && (
        <button
          type="button"
          className="linkbtn self-start text-[12px] text-fg-3"
          aria-expanded={more}
          onClick={() => setMore(!more)}
        >
          {more ? t("accounts.detail.showLess") : t("accounts.detail.showMore")}
        </button>
      )}
    </div>
  );
}

function InfoSkeleton() {
  return (
    <div aria-busy="true" aria-label={t("accounts.detail.loadingInfo")} className="flex flex-col gap-4">
      <span className="flex gap-1.5">
        {[56, 64, 96].map((w) => (
          <Skeleton key={w} width={w} height={22} radius={999} />
        ))}
      </span>
      <span className="grid grid-cols-3 gap-3">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <Skeleton key={i} width={52} height={30} />
        ))}
      </span>
    </div>
  );
}

const PARTS: Record<string, Key> = {
  profile: "accounts.part.profile",
  avatar: "accounts.part.avatar",
  robux: "accounts.part.robux",
  friends: "accounts.part.friends",
  presence: "accounts.part.presence",
  email: "accounts.part.email",
  "2-step": "accounts.part.twoStep",
  subscription: "accounts.part.subscription",
  pin: "accounts.part.pin",
  phone: "accounts.part.phone",
  age: "accounts.part.age",
};
const partName = (id: string) => (PARTS[id] ? t(PARTS[id]) : id);
