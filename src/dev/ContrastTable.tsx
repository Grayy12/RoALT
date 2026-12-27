import { contrast } from "../app/theme";

const PAIRS: [string, string, number][] = [
  ["--fg", "--ground", 4.5],
  ["--fg-2", "--ground", 4.5],
  ["--fg-3", "--ground", 4.5],
  ["--fg-3", "--surface-1", 4.5],
  ["--fg-3", "--surface-2", 4.5],
  ["--fg", "--surface-3", 4.5],
  ["--fg-2", "--surface-3", 4.5],
  ["--on-accent", "--accent", 4.5],
  ["--accent", "--island", 3],
  ["--edge", "--ground", 3],
  ["--edge", "--surface-2", 3],
  ["--focus", "--ground", 3],
  ["--ok", "--ground", 4.5],
  ["--info", "--ground", 4.5],
  ["--attention", "--ground", 4.5],
  ["--warn", "--ground", 4.5],
  ["--err", "--ground", 4.5],
];

function hex(v: string) {
  const c = document.createElement("span");
  c.style.color = v;
  document.body.append(c);
  const rgb = getComputedStyle(c).color.match(/\d+/g)!.slice(0, 3).map(Number);
  c.remove();
  return `#${rgb.map((n) => n.toString(16).padStart(2, "0")).join("")}`;
}

export function ContrastTable({ tick }: { tick: number }) {
  const css = getComputedStyle(document.documentElement);
  void tick;
  return (
    <table className="text-[13px]">
      <tbody>
        {PAIRS.map(([fg, bg, need]) => {
          const [a, b] = [hex(css.getPropertyValue(fg).trim()), hex(css.getPropertyValue(bg).trim())];
          const r = contrast(a, b);
          return (
            <tr key={fg + bg} style={{ color: r >= need ? "var(--fg-2)" : "var(--err)" }}>
              <td className="pe-4">
                {fg} on {bg}
              </td>
              <td className="pe-4 mono">
                {a} / {b}
              </td>
              <td className="mono">
                {r.toFixed(2)} {r >= need ? "ok" : `< ${need}`}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
