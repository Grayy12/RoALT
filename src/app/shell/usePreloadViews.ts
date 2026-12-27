import { useEffect } from "react";
import { whenIdle } from "../../ui/idle";
import { viewChunks } from "./lazyViews";

const LATER_FONTS: readonly (readonly [font: string, sample: string])[] = [
  ['1em "Geist Mono Variable"', "0"],
  ['1em "Geist Variable"', "Ж"],
  ['1em "Geist Variable"', "ạ"],
];

export function usePreloadViews(advanced: boolean) {
  useEffect(() => {
    if (!advanced) return;
    const load = () => {
      viewChunks.forEach((l) => void l());
      LATER_FONTS.forEach(([font, sample]) => void document.fonts?.load(font, sample).catch(() => {}));
    };
    return whenIdle(load, 3000, 1000);
  }, [advanced]);
}
