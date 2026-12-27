import { useQuery } from "@tanstack/react-query";
import { api } from "../../../api";
import { qk } from "../../../data";
import { t } from "../../../i18n";

export function GameName({ placeId, home }: { placeId: number | null; home: boolean }) {
  const g = useQuery({
    queryKey: qk.game(placeId),
    queryFn: () => api.gameInfo(placeId!),
    enabled: placeId !== null,
  }).data;
  return (
    <span className="truncate">
      {placeId === null
        ? t(home ? "launch.target.home" : "dashboard.noGameYet")
        : (g?.name ?? t("dashboard.place", { id: placeId }))}
    </span>
  );
}
