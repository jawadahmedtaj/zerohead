import { useCallback } from "react";
import { useLocation, useNavigate } from "react-router";
import { useApi } from "../api/provider";
import type { CompanyId } from "../api/types";
import { listRouteForDetailPath } from "./routes";
import { useUnsavedGuard } from "../components/UnsavedGuard";

export interface SwitchCompanyOptions {
  /** Called before opening the unsaved-changes confirmation (e.g. close menu/drawer). */
  onBeforeConfirm?: () => void;
  /** Called after the company switch commits (not called if user keeps editing). */
  onSwitched?: () => void;
}

/**
 * Shared company-switch handler used by both `CompanySwitcher` and `WorkspaceBar`.
 * Guards unsaved edits via `UnsavedGuard.confirmLeave` and redirects company-scoped
 * detail routes back to their list route so the newly selected company never hits a 404.
 */
export function useSwitchCompany() {
  const { activeCompanyId, setActiveCompanyId } = useApi();
  const { confirmLeave } = useUnsavedGuard();
  const location = useLocation();
  const navigate = useNavigate();

  return useCallback(
    (companyId: CompanyId, options?: SwitchCompanyOptions) => {
      if (companyId === activeCompanyId) {
        options?.onBeforeConfirm?.();
        return;
      }
      options?.onBeforeConfirm?.();
      confirmLeave(() => {
        setActiveCompanyId(companyId);
        const listRoute = listRouteForDetailPath(location.pathname);
        if (listRoute) {
          void navigate(listRoute);
        }
        options?.onSwitched?.();
      });
    },
    [activeCompanyId, setActiveCompanyId, confirmLeave, location.pathname, navigate],
  );
}
