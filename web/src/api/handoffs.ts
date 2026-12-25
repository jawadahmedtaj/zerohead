import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { QueryClient } from "@tanstack/react-query";
import { queryKeys } from "./events";
import { useApi } from "./provider";
import { hasHandoffs } from "./serverInfo";
import type {
  ApprovalId,
  ApprovalPayload,
  CompanyId,
  HandoffParams,
  HandoffSettings,
  HandoffView,
  HandoffsConfigureParams,
  HandoffsDecideParams,
  HandoffsRevokeParams,
} from "./types";

/** `handoffs.*`: bots that ask each other for work (`plan/51` §5, API level 78). */

function useSupported(): boolean {
  const { connection } = useApi();
  return connection.state === "connected" && hasHandoffs(connection.server);
}

/** Who may ask whom, the pairs, and whether all of it is paused. */
export function useHandoffSettings(companyId: CompanyId | null, enabled = true) {
  const { client } = useApi();
  const supported = useSupported();
  return useQuery<HandoffSettings>({
    queryKey: queryKeys.handoffSettings(companyId ?? ""),
    queryFn: () => client.rpc("handoffs.settings", { company_id: companyId ?? "" }),
    enabled: enabled && supported && Boolean(companyId),
  });
}

function keep(cache: QueryClient, companyId: CompanyId, settings: HandoffSettings) {
  // An answer that comes late must not take a newer one back.
  cache.setQueryData<HandoffSettings>(queryKeys.handoffSettings(companyId), (prev) =>
    prev && prev.revision > settings.revision ? prev : settings,
  );
}

/** After a conflict the settings are read again, so the next press has the revision that holds then. */
const readAgain = (cache: QueryClient, companyId: CompanyId) =>
  cache.invalidateQueries({ queryKey: queryKeys.handoffSettings(companyId) });

export function useConfigureHandoffs() {
  const { client } = useApi();
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (params: HandoffsConfigureParams) => client.rpc("handoffs.configure", params),
    onSuccess: (settings, { company_id }) => keep(cache, company_id, settings),
    onError: (_error, { company_id }) => readAgain(cache, company_id),
  });
}

/** Removes a pair. Work that was started goes on. */
export function useRevokeHandoffPair() {
  const { client } = useApi();
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (params: HandoffsRevokeParams) => client.rpc("handoffs.revoke", params),
    onSuccess: (settings, { company_id }) => keep(cache, company_id, settings),
    onError: (_error, { company_id }) => readAgain(cache, company_id),
  });
}

/** One hand-off with everything about it, for **Open** and for a live line. */
export function useHandoff(companyId: CompanyId | null, handoffId: string | null, enabled = true) {
  const { client } = useApi();
  const supported = useSupported();
  return useQuery<HandoffView>({
    queryKey: queryKeys.handoff(companyId ?? "", handoffId ?? ""),
    queryFn: () => client.rpc("handoffs.get", { company_id: companyId ?? "", handoff_id: handoffId ?? "" }),
    enabled: enabled && supported && Boolean(companyId) && Boolean(handoffId),
  });
}

/** Stops it with everything it started. Nothing of it goes out any more. */
export function useStopHandoff() {
  const { client } = useApi();
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (params: HandoffParams) => client.rpc("handoffs.stop", params),
    onSettled: (_result, _error, { company_id }) =>
      void cache.invalidateQueries({ queryKey: queryKeys.handoffsAll(company_id) }),
  });
}

/** The owner's answer to whether one bot may ask another. The same press twice changes nothing. */
export function useDecideAsk() {
  const { client } = useApi();
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (params: HandoffsDecideParams) => client.rpc("handoffs.decide", params),
    onSuccess: ({ approval }, { company_id }) => {
      cache.setQueryData(queryKeys.approval(company_id, approval.id), approval);
    },
    onSettled: (_result, _error, { company_id, approval_id }) => {
      void cache.invalidateQueries({ queryKey: queryKeys.approval(company_id, approval_id) });
      void cache.invalidateQueries({ queryKey: queryKeys.approvalsAll(company_id) });
      void cache.invalidateQueries({ queryKey: queryKeys.inbox(company_id) });
      void cache.invalidateQueries({ queryKey: queryKeys.handoffsAll(company_id) });
      // **Always allow** adds a pair.
      void cache.invalidateQueries({ queryKey: queryKeys.handoffSettings(company_id) });
    },
  });
}

/**
 * Everything an approval would send. First its beginning, and all of it when the owner opens it. It
 * never changes once it was asked, and it goes to no other place than the owner's own screen.
 */
export function useApprovalPayload(companyId: CompanyId | null, approvalId: ApprovalId | null, whole = false) {
  const { client } = useApi();
  const supported = useSupported();
  return useQuery<ApprovalPayload>({
    queryKey: queryKeys.approvalPayload(companyId ?? "", approvalId ?? "", whole),
    queryFn: () =>
      client.rpc("approvals.payload", { company_id: companyId ?? "", approval_id: approvalId ?? "", ...(whole ? { whole } : {}) }),
    enabled: supported && Boolean(companyId) && Boolean(approvalId),
    staleTime: Infinity,
    gcTime: 60_000,
  });
}
