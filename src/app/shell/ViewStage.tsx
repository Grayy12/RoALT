import { ViewTransition, type ViewTransitionProps } from "react";
import { viewTransitionsDisabled } from "../platform";

export function ViewStage({ still, children, ...pour }: ViewTransitionProps & { still: boolean }) {
  return still || viewTransitionsDisabled() ? children : <ViewTransition {...pour}>{children}</ViewTransition>;
}
