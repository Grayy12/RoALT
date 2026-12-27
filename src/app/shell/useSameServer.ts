import { useState } from "react";
import type { SameServer } from "../../api";
import { readStored, writeStored } from "../../ui/stored";

const SAME_SERVER_KEY = "roalt.sameServer";
const SAME_SERVERS: readonly SameServer[] = [
  "off",
  "pickFirst",
  "followFirst",
  "ownPrivate",
  "randomPublic",
  "closest",
  "mostFull",
  "mostEmpty",
];
function readSameServer(): SameServer {
  const raw = readStored(SAME_SERVER_KEY);
  return SAME_SERVERS.includes(raw as SameServer) ? (raw as SameServer) : "off";
}

export function useSameServer() {
  const [sameServer, setSameServerState] = useState<SameServer>(readSameServer);
  const setSameServer = (next: SameServer) => {
    setSameServerState(next);
    writeStored(SAME_SERVER_KEY, next);
  };
  return [sameServer, setSameServer] as const;
}
