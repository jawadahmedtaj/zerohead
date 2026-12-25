import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { queryKeys } from "./events";
import { useApi } from "./provider";
import { hasAppSignIn } from "./serverInfo";
import type {
  AppSignIn,
  AppSignInAppsResult,
  AppSignInParams,
  AppSignInStartParams,
  CompanyId,
} from "./types";

/**
 * Signing in to an app (`app_sign_in.*`, `plan/52`, API level 75).
 *
 * Start answers a sign-in with the app's page in `url`. Draw that as a normal link that opens in
 * a new window (`target="_blank" rel="noopener noreferrer"`): a window opened by a script after
 * the answer came is one a browser blocks. The rest happens on the computer, which says
 * `app_sign_in.changed`, so a screen only draws `state` and `reason`.
 */

function useSupported(): boolean {
  const { connection } = useApi();
  return connection.state === "connected" && hasAppSignIn(connection.server);
}

/** The apps zerohead can sign in to, which are connected, and the sign-in that waits for each. */
export function useSignInApps(companyId: CompanyId | null) {
  const { client } = useApi();
  const supported = useSupported();
  return useQuery<AppSignInAppsResult>({
    queryKey: queryKeys.signInApps(companyId ?? ""),
    queryFn: () => client.rpc("app_sign_in.apps", { company_id: companyId! }),
    enabled: supported && Boolean(companyId),
  });
}

/**
 * One sign-in, kept current by its event. An ID the computer no longer knows (it was restarted)
 * is answered as `ended` with a reason, never as an error.
 */
export function useAppSignIn(companyId: CompanyId | null, id: string | null) {
  const { client } = useApi();
  const supported = useSupported();
  return useQuery<AppSignIn>({
    queryKey: queryKeys.appSignIn(companyId ?? "", id ?? ""),
    queryFn: async () =>
      (await client.rpc("app_sign_in.get", { company_id: companyId!, sign_in_id: id! })).sign_in,
    enabled: supported && Boolean(companyId) && Boolean(id),
    // The owner is in another window meanwhile, and a phone drops the connection there.
    refetchOnWindowFocus: "always",
  });
}

function useKeep() {
  const queryClient = useQueryClient();
  return (companyId: CompanyId, signIn: AppSignIn) => {
    queryClient.setQueryData(queryKeys.appSignIn(companyId, signIn.id), signIn);
    void queryClient.invalidateQueries({ queryKey: queryKeys.signInApps(companyId) });
  };
}

/** `app_id` for a new connection, or `connector_id` to sign in to a connector again. */
export function useStartAppSignIn() {
  const { client } = useApi();
  const keep = useKeep();
  return useMutation({
    mutationFn: async (params: AppSignInStartParams) =>
      (await client.rpc("app_sign_in.start", params)).sign_in,
    onSuccess: (signIn, params) => keep(params.company_id, signIn),
  });
}

/** Ends a sign-in that is waiting. One that is over already is answered as it is. */
export function useCancelAppSignIn() {
  const { client } = useApi();
  const keep = useKeep();
  return useMutation({
    mutationFn: async (params: AppSignInParams) =>
      (await client.rpc("app_sign_in.cancel", params)).sign_in,
    onSuccess: (signIn, params) => keep(params.company_id, signIn),
  });
}
