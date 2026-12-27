import type { TimetableRule } from "../../api";
import { fmtClock, fmtDate, t } from "../../i18n";

const pad = (n: number) => String(n).padStart(2, "0");

export const inputTime = (minuteOfDay: number) => `${pad(Math.floor(minuteOfDay / 60))}:${pad(minuteOfDay % 60)}`;

export function minuteOf(time: string) {
  const [h, m] = time.split(":").map(Number);
  return h * 60 + m;
}

const clock = (minuteOfDay: number) => fmtClock(new Date(2000, 0, 1, 0, minuteOfDay));

export const repeats = (rule: TimetableRule) =>
  rule.everyDays === 1
    ? t("timetable.daily", { time: clock(rule.minuteOfDay) })
    : t("timetable.everyDays", { count: rule.everyDays, time: clock(rule.minuteOfDay) });

export const fmtRun = (at: Date | number) =>
  fmtDate(at, { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });

export const nextRun = (rule: TimetableRule, date: string) =>
  fmtRun(new Date(`${date}T${inputTime(rule.minuteOfDay)}`));
