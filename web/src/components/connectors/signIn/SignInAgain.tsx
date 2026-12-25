import { useState } from "react";
import { useConnectors } from "../../../api/hooks";
import type { CompanyId, ConnectorId } from "../../../api/types";
import { SignInSheet } from "./SignInSheet";
import "./signIn.css";

/**
 * The one button that puts a signed-out app right, wherever the owner reads about it: Home, an
 * item of the Inbox, the list of connectors. It draws nothing for a connector that is fine.
 *
 * Its dialog lives in it, so keep it mounted while `onOpenChange` says it is open: the item it
 * stands in is answered the moment the sign-in is finished, and the owner should still read that
 * it worked.
 */
export function SignInAgain({
  companyId,
  connectorId,
  onOpenChange,
}: {
  companyId: CompanyId;
  connectorId: ConnectorId;
  onOpenChange?: (open: boolean) => void;
}) {
  const connector = useConnectors(companyId).data?.find((c) => c.id === connectorId);
  const [open, setOpen] = useState(false);
  const show = (next: boolean) => {
    setOpen(next);
    onOpenChange?.(next);
  };
  if (!connector?.sign_in) return null;
  return (
    <>
      {connector.sign_in.needs_sign_in || open ? (
        <button type="button" className="btn app-again" onClick={() => show(true)}>
          Sign in to {connector.name} again
        </button>
      ) : null}
      {open ? (
        <SignInSheet
          companyId={companyId}
          appId={connector.sign_in.app_id}
          appName={connector.name}
          connectorId={connector.id}
          onClose={() => show(false)}
        />
      ) : null}
    </>
  );
}
