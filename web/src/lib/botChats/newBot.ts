import type { AgentsCreateParams, CompanyId } from "../../api/types";
import type { NewBot } from "../../components/bots/types";

/** Longer than a role may be: the rest stands in the bot's instructions. */
const ROLE_CHARS = 200;

/** One text says what a bot does. It is its role, and its instructions when it is longer than one. */
export function newBotParams(companyId: CompanyId, { name, what, harness, model }: NewBot): AgentsCreateParams {
  const line = what.split(/\r?\n/)[0]!.trim();
  const short = line === what.trim() && [...line].length <= ROLE_CHARS;
  return {
    company_id: companyId,
    name,
    title: [...line].slice(0, ROLE_CHARS).join(""),
    adapter: harness,
    ...(model ? { adapter_config: { model } } : {}),
    ...(short ? {} : { instructions: what }),
  };
}
