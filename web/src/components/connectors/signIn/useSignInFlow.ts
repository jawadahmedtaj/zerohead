import { useCallback, useEffect, useRef, useState } from "react";
import { useAppSignIn, useCancelAppSignIn, useSignInApps, useStartAppSignIn } from "../../../api/appSignIn";
import { useConnectors } from "../../../api/hooks";
import { useApi } from "../../../api/provider";
import { isApiError } from "../../../api/types";
import type { AppSignIn, CompanyId, ConnectorId, SignInApp } from "../../../api/types";
import { forgetPressed, isOnComputer, keepPressed, readPressed, signInKey } from "../../../lib/appSignIn";

/** Where the dialog of an app is. `url` is only ever the address of a link. */
export type SignInPhase =
  | { at: "loading" }
  | { at: "unavailable"; why: string }
  | { at: "starting" }
  /** `elsewhere`: the page only comes back on the computer itself, and this is another device. */
  | { at: "ready"; url: string; elsewhere: boolean; resumed: boolean }
  | { at: "waiting"; url: string | null; until: number }
  | { at: "connected"; connectorId: ConnectorId | null }
  | { at: "over"; how: "refused" | "ended" | "failed"; why: string | null };

const NOT_STARTED = "zerohead could not start the sign-in. Try again.";

/** What the computer said, unless it is about the connection itself, which has words of its own. */
function startProblem(error: unknown): string {
  return isApiError(error) && error.code !== "internal" && error.message.trim() ? error.message.trim() : NOT_STARTED;
}

/**
 * One sign-in, from opening the dialog to the end (`plan/52` §3). Opening starts it, because the
 * button must be a link that is there before the press: a window that a script opens after an
 * answer is one a browser blocks. So leaving before the press takes it back, and leaving after it
 * does not. Everything after the press comes from the computer.
 */
export function useSignInFlow({
  companyId,
  appId,
  connectorId,
}: {
  companyId: CompanyId;
  appId: string;
  connectorId?: ConnectorId;
}) {
  const { connection, hosted, isRemote } = useApi();
  const appsQuery = useSignInApps(companyId);
  const connectors = useConnectors(companyId);
  const { mutateAsync: start, isPending: starting } = useStartAppSignIn();
  const { mutateAsync: cancel, isPending: cancelling } = useCancelAppSignIn();

  const key = signInKey(companyId, appId, connectorId);
  const [id, setId] = useState<string | null>(() => readPressed(key));
  const [pressed, setPressed] = useState(id !== null);
  const [problem, setProblem] = useState<string | null>(null);
  const app: SignInApp | undefined = appsQuery.data?.apps.find((a) => a.id === appId);
  const open = app?.sign_in?.state === "waiting" && app.sign_in.connector_id === connectorId ? app.sign_in : undefined;
  const flow = useAppSignIn(companyId, id);
  const signIn: AppSignIn | undefined = flow.data ?? (open?.id === id ? open : undefined);

  // What leaving needs to know, also when the page itself goes away.
  const mounted = useRef(false);
  const begun = useRef(false);
  const sending = useRef(false);
  const own = useRef<string | null>(null);
  const wasPressed = useRef(pressed);
  const latest = useRef(signIn);
  latest.current = signIn;

  const takeBack = useCallback(
    (signInId: string) => void cancel({ company_id: companyId, sign_in_id: signInId }).catch(() => {}),
    [cancel, companyId],
  );

  const begin = useCallback(async () => {
    if (sending.current) return;
    sending.current = true;
    setProblem(null);
    forgetPressed(key);
    wasPressed.current = false;
    setPressed(false);
    try {
      const started = await start({
        company_id: companyId,
        ...(connectorId ? { connector_id: connectorId } : { app_id: appId }),
      });
      // Closed while the answer was on its way.
      if (!mounted.current) return takeBack(started.id);
      own.current = started.id;
      setId(started.id);
    } catch (error) {
      if (mounted.current) {
        setId(null);
        setProblem(startProblem(error));
      }
    } finally {
      sending.current = false;
    }
  }, [appId, companyId, connectorId, key, start, takeBack]);

  const ready = appsQuery.data !== undefined && !appsQuery.data.unavailable;
  const openId = open?.id;
  useEffect(() => {
    // One that waits already is gone on with, also when an answer to our own start was lost.
    if (id === null && openId && !sending.current) {
      begun.current = true;
      setProblem(null);
      setId(openId);
    } else if (id === null && ready && !begun.current) {
      begun.current = true;
      void begin();
    }
  }, [begin, id, openId, ready]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      // Later, because React may only be mounting this twice to try it.
      setTimeout(() => {
        if (mounted.current || !own.current || wasPressed.current) return;
        const last = latest.current;
        if (last && last.id === own.current && last.state !== "waiting") return;
        takeBack(own.current);
      });
    };
  }, [takeBack]);

  // It may be connected without this sign-in: from another window, or another device.
  const before = useRef<{ connectors: ReadonlySet<ConnectorId>; signedInAt: number } | null>(null);
  const connector = connectorId ? connectors.data?.find((c) => c.id === connectorId) : undefined;
  if (before.current === null && (connectorId ? connector : app)) {
    before.current = {
      connectors: new Set(app?.connector_ids),
      signedInAt: connector?.sign_in?.signed_in_at ?? 0,
    };
  }
  const now = connector?.sign_in;
  const byOther = connectorId
    ? now && !now.needs_sign_in && before.current && now.signed_in_at > before.current.signedInAt
      ? connectorId
      : undefined
    : app?.connector_ids.find((c) => before.current && !before.current.connectors.has(c));

  function phase(): SignInPhase {
    if (signIn?.state === "connected") return { at: "connected", connectorId: signIn.connector_id ?? byOther ?? connectorId ?? null };
    if (byOther) return { at: "connected", connectorId: byOther };
    if (starting) return { at: "starting" };
    if (signIn?.state === "waiting") {
      if (pressed) return { at: "waiting", url: signIn.url ?? null, until: signIn.ends_at };
      if (!signIn.url) return { at: "starting" };
      return {
        at: "ready",
        url: signIn.url,
        elsewhere: signIn.only_on_computer && !isOnComputer({ hosted, isRemote }, window.location.hostname),
        resumed: own.current !== signIn.id,
      };
    }
    if (signIn) return { at: "over", how: signIn.state, why: signIn.reason ?? null };
    if (id !== null && flow.isError) return { at: "over", how: "failed", why: null };
    if (problem) return { at: "over", how: "failed", why: problem };
    if (id !== null) return { at: "loading" };
    if (appsQuery.data?.unavailable) return { at: "unavailable", why: appsQuery.data.unavailable };
    if (appsQuery.isError) return { at: "over", how: "failed", why: NOT_STARTED };
    return appsQuery.data ? { at: "starting" } : { at: "loading" };
  }
  const at = phase();

  // Nothing is left to go on with after a reload.
  const done = at.at === "connected" || at.at === "over";
  useEffect(() => {
    if (done) return () => forgetPressed(key);
  }, [done, key]);

  return {
    app,
    /** The one being signed in to again, once it is known. */
    connector,
    phase: at,
    lost: connection.state !== "connected",
    cancelling,
    /** The press on the link. The browser follows the link itself. */
    press() {
      if (!signIn || wasPressed.current) return;
      wasPressed.current = true;
      keepPressed(key, signIn.id);
      // After the browser has followed the link, which is not drawn any more then.
      setTimeout(() => setPressed(true));
    },
    async tryAgain() {
      begun.current = true;
      setProblem(null);
      if (appsQuery.isError) {
        const again = await appsQuery.refetch();
        if (!again.data || again.data.unavailable) return;
      }
      await begin();
    },
    /** Ends a sign-in that waits. It may be over by then, so what it was is answered. */
    async giveUp(): Promise<AppSignIn | undefined> {
      if (signIn?.state !== "waiting") return signIn;
      return await cancel({ company_id: companyId, sign_in_id: signIn.id });
    },
  };
}
