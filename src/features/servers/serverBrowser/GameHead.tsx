import type { GameInfo } from "../../../api";
import { fmtNum, t, tx } from "../../../i18n";
import { Skeleton } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { Icon } from "../../../ui/Icon";
import { copyRoaltLink } from "../../launch/target";

export function GameHead({ game: g, drawer, onDetails }: { game: GameInfo; drawer: boolean; onDetails?: () => void }) {
  const Name = drawer ? "h3" : "h1";
  return (
    <div className="flex items-center gap-4 min-w-0">
      {g.iconUrl ? (
        <img src={g.iconUrl} alt="" loading="lazy" className="srv-icon object-cover" />
      ) : (
        <span aria-hidden="true" className="srv-icon srv-icon-none">
          <Icon name="grid" size={20} />
        </span>
      )}
      <div className="flex-1 flex flex-col gap-0.5 min-w-0">
        <div className="flex items-baseline gap-2 min-w-0">
          <Name className={`${drawer ? "section-title" : "page-title"} truncate min-w-0`}>{g.name}</Name>
          <span className="text-fg-2 truncate flex-none max-w-[40%]">
            {t("servers.byCreator", { creator: g.creator })}
          </span>
        </div>
        {!drawer && (
          <span className="srv-ids mono meta selectable">
            {t("servers.placeUniverse", { place: g.placeId, universe: g.universeId })}
          </span>
        )}
        <span className="flex items-center gap-2 text-[13px]">
          <span aria-hidden="true" className="status-mark text-ok" />
          {tx(
            "servers.playing",
            { count: g.playing, num: <span className="mono">{fmtNum(g.playing)}</span> },
            { dim: (s) => <span className="text-fg-3">{s}</span> },
          )}
          {onDetails && (
            <Button size="sm" variant="ghost" icon="info" onClick={onDetails}>
              {t("game.details")}
            </Button>
          )}
          {!drawer && (
            <Button
              size="sm"
              variant="ghost"
              icon="link"
              onClick={() => copyRoaltLink({ kind: "place", placeId: g.placeId, launchData: null })}
            >
              {t("share.copyLink")}
            </Button>
          )}
        </span>
      </div>
    </div>
  );
}

export function GameHeadGhost({ drawer }: { drawer: boolean }) {
  return (
    <div aria-hidden="true" className="flex items-center gap-4">
      <span className="skel srv-icon" style={{ borderRadius: "var(--r-md)" }} />
      <div className="flex flex-col gap-2">
        <Skeleton width={drawer ? 160 : 220} height={drawer ? 16 : 24} />
        {!drawer && (
          <div className="srv-ids">
            <Skeleton width={250} />
          </div>
        )}
        <Skeleton width={110} />
      </div>
    </div>
  );
}
