import { useMemo } from "react";
import { useBotSearch } from "../../api/botChats";
import type { CompanyId } from "../../api/types";
import { ChatSearch } from "../../components/bots/ChatSearch";
import type { SearchHit } from "../../components/bots/chatTypes";
import { chatPath } from "../../lib/botChats/address";
import type { WireBot } from "../../lib/botChats/rows";
import { loadable } from "./Panel";
import { linkTo, type GoTo } from "./places";

/** The messages found in all chats and threads. The search stays in the address, so Back returns to it. */
export function SearchHits({
  companyId,
  search,
  mainOf,
  now,
  go,
}: {
  companyId: CompanyId;
  search: string;
  mainOf: readonly WireBot[];
  now: number;
  go: GoTo;
}) {
  const query = useBotSearch(companyId, search);
  const mains = useMemo(() => new Set(mainOf.map((bot) => bot.task_id)), [mainOf]);
  const hits = loadable(query, (data) =>
    data.pages
      .flatMap((page) => page.hits)
      .map((hit): SearchHit => ({ ...hit, from: hit.kind === "owner" ? "owner" : "bot" })),
  );
  return (
    <ChatSearch
      search={search}
      hits={hits}
      now={now}
      link={(hit) =>
        linkTo(go, chatPath({ agentId: hit.agent_id, ...(mains.has(hit.task_id) ? {} : { taskId: hit.task_id }), at: hit.seq, search }))
      }
      onRetry={() => void query.refetch()}
      more={
        query.hasNextPage
          ? { loading: query.isFetchingNextPage, failed: query.isFetchNextPageError, onLoad: () => void query.fetchNextPage() }
          : undefined
      }
    />
  );
}
