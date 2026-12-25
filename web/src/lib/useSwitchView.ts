import { useCallback, useEffect } from "react";
import { useLocation, useNavigate } from "react-router";
import { useApi } from "../api/provider";
import { useUnsavedGuard } from "../components/UnsavedGuard";
import { placeIn, rememberPlace, setView, type ViewChoice } from "./view";

/** What a place belongs to: an address with IDs of one company says nothing in another. */
function useOwner(): string {
  const { activeCompanyId, activeRemoteId } = useApi();
  return `${activeRemoteId ?? "local"}/${activeCompanyId ?? ""}`;
}

/** Remembers where he is, for the way back from the other view. Once, in the shell. */
export function useRememberPlace(): void {
  const owner = useOwner();
  const { pathname, search, hash } = useLocation();
  useEffect(() => rememberPlace(owner, pathname + search + hash), [owner, pathname, search, hash]);
}

/** Saves the choice and goes back to where he was in that view. */
export function useSwitchView(): (view: ViewChoice) => void {
  const owner = useOwner();
  const navigate = useNavigate();
  const { confirmLeave } = useUnsavedGuard();
  return useCallback(
    (view) =>
      confirmLeave(() => {
        setView(view);
        // `kept`: the screen comes back as it was left, also where it was scrolled to.
        void navigate(placeIn(view, owner), { state: { kept: true } });
      }),
    [confirmLeave, navigate, owner],
  );
}
