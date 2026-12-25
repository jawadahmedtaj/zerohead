import type { Agent, MemoryGraphLink, MemoryGraphPage, Project, Task, Team } from "../api/types";
import { buildCompanyGraph, type CompanyGraph, type CompanyGraphInput } from "../lib/companyGraph";
import { ADA, COMPANY } from "./harness";

/** Made-up records for the Graph's tests. */
export const memoryPageOf = (
  path: string,
  extra: Partial<MemoryGraphPage> = {},
): MemoryGraphPage => ({
  path,
  title: path.split("/").pop()?.replace(/\.md$/, "") ?? path,
  folder: path.split("/")[0] ?? "",
  tags: [],
  ...extra,
});

export const memoryLinkOf = (
  from: string,
  to: string,
  kind: MemoryGraphLink["kind"] = "references",
): MemoryGraphLink => ({ from, to, kind });
export const agentOf = (id: string, extra: Partial<Agent> = {}): Agent => ({
  ...ADA,
  id,
  name: id[0]!.toUpperCase() + id.slice(1),
  title: "Engineer",
  ...extra,
});

export const teamOf = (id: string, extra: Partial<Team> = {}): Team => ({
  id,
  name: id[0]!.toUpperCase() + id.slice(1),
  created_at: 1,
  updated_at: 1,
  ...extra,
});

export const projectOf = (id: string, extra: Partial<Project> = {}): Project => ({
  id,
  name: id[0]!.toUpperCase() + id.slice(1),
  path: `/secret/${id}`,
  environment: "secret-environment",
  created_at: 1,
  updated_at: 1,
  ...extra,
});

let nextNumber = 1;
export const taskOf = (id: string, extra: Partial<Task> = {}): Task => ({
  id,
  number: nextNumber++,
  title: `Task ${id}`,
  description: "secret-description",
  status: "todo",
  kind: "work",
  priority: "medium",
  project_id: null,
  assignee_agent_id: null,
  parent_task_id: null,
  created_by: "user",
  checkout_run_id: null,
  status_version: 1,
  blocked_by: [],
  created_at: 1,
  updated_at: 1,
  ...extra,
});

export function graphOf(input: Partial<CompanyGraphInput>): CompanyGraph {
  return buildCompanyGraph({
    company: COMPANY,
    agents: [],
    teams: [],
    projects: [],
    tasks: [],
    memory: { pages: [], links: [] },
    attachmentsKnown: true,
    teamsKnown: true,
    lines: new Map(),
    runs: [],
    approvals: [],
    unseenFailed: [],
    teamTasks: [],
    now: 1_000,
    ...input,
  });
}

/** A large company: every tenth agent leads one team of nine, and every agent has ten tasks. */
export function largeCompany(agentCount: number) {
  const agents: Agent[] = [];
  const teams: Team[] = [];
  const tasks: Task[] = [];
  const projects = Array.from({ length: 40 }, (_, i) => projectOf(`project-${i}`));
  for (let i = 0; i < agentCount; i += 1) {
    const lead = i - (i % 10);
    if (i === lead) {
      agents.push(agentOf(`agent-${i}`, { created_at: i, reports_to: i === 0 ? null : "agent-0" }));
      teams.push(teamOf(`team-${i}`, { parent_agent_id: `agent-${i}`, created_at: i }));
    } else {
      agents.push(agentOf(`agent-${i}`, { created_at: i, reports_to: `agent-${lead}`, team_id: `team-${lead}`, project_ids: [`project-${i % 40}`] }));
    }
    for (let t = 0; t < 10; t += 1) {
      tasks.push(
        taskOf(`task-${i}-${t}`, {
          assignee_agent_id: t === 9 ? null : `agent-${i}`,
          project_id: `project-${(i + t) % 40}`,
          parent_task_id: t > 0 ? `task-${i}-0` : null,
          blocked_by: t > 1 ? [`task-${i}-${t - 1}`] : [],
          updated_at: i * 10 + t,
        }),
      );
    }
  }
  return { agents, teams, tasks, projects };
}
