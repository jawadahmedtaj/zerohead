import { useMutation, useQueryClient } from "@tanstack/react-query";
import { queryKeys } from "../../api/events";
import { useApi } from "../../api/provider";
import type { BotConversation, CompanyId, TaskId } from "../../api/types";

/**
 * Tries a reply that failed or was stopped again. `bot_chats.retry` is not in the generated methods
 * yet. Once `api/botChats.ts` has this hook, that one takes its place.
 */
export function useRetryReply() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { company_id: CompanyId; task_id: TaskId; seq: number; key: string }) =>
      (client.rpc as unknown as (method: string, params: unknown) => Promise<{ chat: BotConversation }>).call(
        client,
        "bot_chats.retry",
        params,
      ),
    onSettled: (_result, _error, { company_id, task_id }) =>
      void queryClient.invalidateQueries({ queryKey: queryKeys.botChat(company_id, task_id) }),
  });
}
