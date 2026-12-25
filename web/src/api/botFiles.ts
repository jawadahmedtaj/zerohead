import { useMemo } from "react";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import type { QueryClient, UseQueryResult } from "@tanstack/react-query";
import { NOTES_FILE, charCount, fileOf, LONG_TEXT_CHARS } from "../lib/botFiles";
import { hearBotFiles, queryKeys } from "./events";
import { useApi } from "./provider";
import { hasBotFiles } from "./serverInfo";
import {
  isApiError,
  type AgentId,
  type BotFilesResolveParams,
  type BotFilesSetAccessParams,
  type BotFilesView,
  type CompanyId,
} from "./types";

/**
 * `bot_files.*` (`plan/51` §6, API level 72). Asking compares the files on the computer, so only
 * an agent whose files were opened here, or that the computer named in `bot_files.changed`, is
 * asked about. Nothing asks for every agent.
 */

type Client = ReturnType<typeof useApi>["client"];

function viewQuery(client: Client, queryClient: QueryClient, companyId: CompanyId, agentId: AgentId) {
  return {
    queryKey: queryKeys.botFiles(companyId, agentId),
    queryFn: async (): Promise<BotFilesView> => {
      const view = await client.rpc("bot_files.get", { company_id: companyId, agent_id: agentId });
      hearBotFiles(queryClient, companyId, agentId);
      return view;
    },
  };
}

function useSupported(): boolean {
  const { connection } = useApi();
  return connection.state === "connected" && hasBotFiles(connection.server);
}

/** One agent's files, for the screen that shows them. Compared again when the owner comes back to it. */
export function useBotFiles(companyId: CompanyId | null, agentId: AgentId | null, enabled = true) {
  const { client } = useApi();
  const queryClient = useQueryClient();
  const supported = useSupported();
  return useQuery<BotFilesView>({
    ...viewQuery(client, queryClient, companyId ?? "", agentId ?? ""),
    enabled: enabled && supported && Boolean(companyId) && Boolean(agentId),
    staleTime: 0,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
}

// Module-level, so the combined result keeps its identity while the answers do not change.
const views = (results: UseQueryResult<BotFilesView>[]) => results.flatMap((q) => (q.data ? [q.data] : []));

/** The files already heard of, of these agents: what Home, Team and the sidebar can know. */
export function useHeardBotFiles(companyId: CompanyId | null, agentIds: readonly AgentId[]): BotFilesView[] {
  const { client } = useApi();
  const queryClient = useQueryClient();
  const supported = useSupported();
  const heard = useQuery<AgentId[]>({
    queryKey: queryKeys.botFilesHeard(companyId ?? ""),
    queryFn: () => [],
    enabled: false,
    gcTime: Infinity,
  }).data;
  const ids = useMemo(() => agentIds.filter((id) => heard?.includes(id)), [agentIds, heard]);
  return useQueries({
    queries: ids.map((agentId) => ({
      ...viewQuery(client, queryClient, companyId ?? "", agentId),
      enabled: supported && Boolean(companyId),
    })),
    combine: views,
  });
}

function keep(queryClient: QueryClient, companyId: CompanyId, view: BotFilesView) {
  queryClient.setQueryData(queryKeys.botFiles(companyId, view.agent_id), view);
}

/** Asks for the files again, apart from the page's own query, and rejects when no answer comes. */
export function useReloadBotFiles() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { company_id: CompanyId; agent_id: AgentId }) => client.rpc("bot_files.get", params),
    onSuccess: (view, params) => keep(queryClient, params.company_id, view),
  });
}

/** The owner's decision about a changed file or a suggestion. */
export function useResolveBotFile() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: BotFilesResolveParams) => client.rpc("bot_files.resolve", params),
    onSuccess: (view, params) => {
      keep(queryClient, params.company_id, view);
      // `soul.md` is the agent's instructions too.
      void queryClient.invalidateQueries({ queryKey: queryKeys.agent(params.company_id, params.agent_id) });
      void queryClient.invalidateQueries({ queryKey: queryKeys.agents(params.company_id) });
      void queryClient.invalidateQueries({ queryKey: queryKeys.inbox(params.company_id) });
    },
  });
}

/** Whether an agent that works on its own may read company memory. */
export function useSetBotAccess() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: BotFilesSetAccessParams) => client.rpc("bot_files.set_access", params),
    onSuccess: (view, params) => {
      keep(queryClient, params.company_id, view);
      void queryClient.invalidateQueries({ queryKey: queryKeys.memorySearchAll(params.company_id, params.agent_id) });
    },
    // The next press has to go out with the revision that holds then.
    onError: (_error, params) =>
      queryClient.invalidateQueries({ queryKey: queryKeys.botFiles(params.company_id, params.agent_id) }),
  });
}

const CHANGED_MEANWHILE = "These notes changed in the meantime. Look at them again.";

/**
 * Saves `memory.md` over the text that was on the screen. The files' answer has no revision for
 * one text, so it is read first, and the computer refuses the write if anything came between.
 */
export function useSaveBotNotes() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (params: { company_id: CompanyId; agent_id: AgentId; content: string; shown: string }) => {
      const page = { company_id: params.company_id, agent_id: params.agent_id, path: NOTES_FILE };
      const now = (await client.rpc("memory.read", page)).page;
      if (now.content !== params.shown) throw new Error(CHANGED_MEANWHILE);
      try {
        return await client.rpc("memory.write", { ...page, content: params.content, base_revision: now.revision });
      } catch (error) {
        throw isApiError(error) && error.code === "conflict" ? new Error(CHANGED_MEANWHILE) : error;
      }
    },
    onSuccess: (_result, { company_id, agent_id, content }) => {
      // The line closes on the new text, before the files are compared again.
      queryClient.setQueryData<BotFilesView>(queryKeys.botFiles(company_id, agent_id), (view) => {
        const notes = fileOf(view, NOTES_FILE);
        if (!view || !notes) return view;
        const saved = { ...notes, approved: content, long: charCount(content) > LONG_TEXT_CHARS };
        return { ...view, files: view.files.map((file) => (file === notes ? saved : file)) };
      });
    },
    onSettled: (_result, _error, params) => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.botFiles(params.company_id, params.agent_id) });
    },
  });
}
