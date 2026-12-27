import { useEffect, useRef, useState } from "react";
import { api, type AccountSummary } from "../../../api";
import { t } from "../../../i18n";
import { toastError } from "../../../ui/Toast";

const PREVIEW_MS = 6000;

export function useLayoutPreview(chosen: AccountSummary[]) {
  const [previewing, setPreviewing] = useState(false);
  const previewTimer = useRef(0);
  useEffect(() => () => clearTimeout(previewTimer.current), []);
  const previewLayout = () =>
    void api
      .layoutPreview(
        chosen.map((a) => a.id),
        t("launch.layoutPreviewRunning"),
      )
      .then(() => {
        setPreviewing(true);
        clearTimeout(previewTimer.current);
        previewTimer.current = window.setTimeout(() => setPreviewing(false), PREVIEW_MS);
      }, toastError);
  const stopPreview = () => {
    clearTimeout(previewTimer.current);
    setPreviewing(false);
    void api.layoutPreviewStop().catch(toastError);
  };
  return { previewing, previewLayout, stopPreview };
}
