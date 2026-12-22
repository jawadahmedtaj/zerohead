//! Linear GraphQL. Variables keep external identifiers and comment text out of query syntax.
use super::*;
use serde_json::json;

pub struct Linear(Transport);

impl Default for Linear {
    fn default() -> Self {
        Self(Transport::new("https://api.linear.app/graphql"))
    }
}

impl Linear {
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(base: &str) -> Self {
        Self(Transport::new(base))
    }

    async fn query(
        &self,
        auth: &TrackerAuth,
        query: &str,
        variables: Value,
        budget: &mut usize,
    ) -> Result<Value> {
        let req = self
            .0
            .request(http::Method::POST, "")?
            .json(&json!({"query":query,"variables":variables}));
        let mut res = self.0.send(auth, req, budget).await?;
        if !res["errors"].is_null() && res["errors"] != json!([]) || !res["data"].is_object() {
            return Err(TrackerError::Invalid);
        }
        Ok(res["data"].take())
    }

    async fn pages(
        &self,
        auth: &TrackerAuth,
        query: &str,
        mut variables: Value,
        key: &str,
        budget: &mut usize,
    ) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        for _ in 0..MAX_PAGES {
            let mut data = self.query(auth, query, variables.clone(), budget).await?;
            let page = &mut data[key];
            items.append(page["nodes"].as_array_mut().ok_or(TrackerError::Invalid)?);
            let info = &page["pageInfo"];
            if !info["hasNextPage"].as_bool().ok_or(TrackerError::Invalid)? {
                return Ok(items);
            }
            let after = field(info, "endCursor")?;
            if variables["after"] == after {
                return Err(TrackerError::Invalid);
            }
            variables["after"] = after.into();
        }
        Err(TrackerError::Limit)
    }
}

const TEAMS: &str = "query Teams($after:String){ teams(first:50,after:$after){ nodes{id name} pageInfo{hasNextPage endCursor} } }";
const PROJECTS: &str = "query Projects($after:String){ projects(first:50,after:$after){ nodes{id name teams{nodes{id}}} pageInfo{hasNextPage endCursor} } }";
const STATES: &str = "query States($after:String){ workflowStates(first:100,after:$after){ nodes{id name type team{id}} pageInfo{hasNextPage endCursor} } }";
const ISSUES: &str = "query Issues($filter:IssueFilter!,$after:String){
 issues(first:25,after:$after,filter:$filter,orderBy:updatedAt) {
  nodes{id identifier title description url state{id name type} priority updatedAt team{id} project{id}
        comments(first:20,orderBy:createdAt){nodes{id body}}}
  pageInfo{hasNextPage endCursor}
 }
}";

fn state(v: &Value) -> Result<TrackerTargetState> {
    Ok(TrackerTargetState {
        id: field(v, "id")?,
        name: field(v, "name")?,
        state_type: v["type"].as_str().map(str::to_owned),
    })
}

#[async_trait]
impl TrackerProvider for Linear {
    fn kind(&self) -> TrackerKind {
        TrackerKind::Linear
    }

    async fn test_connection(&self, auth: &TrackerAuth) -> Result<TrackerWorkspaceInfo> {
        let mut budget = MAX_BODY;
        let data = self
            .query(
                auth,
                "query Viewer { viewer { id name organization { id name } } }",
                json!({}),
                &mut budget,
            )
            .await?;
        let org = &data["viewer"]["organization"];
        Ok(TrackerWorkspaceInfo {
            viewer_label: field(&data["viewer"], "name")
                .or_else(|_| field(&data["viewer"], "id"))
                .ok(),
            id: field(org, "id")?,
            name: field(org, "name")?,
        })
    }

    async fn discover_containers(&self, auth: &TrackerAuth) -> Result<Vec<TrackerContainer>> {
        let workspace = self.test_connection(auth).await?;
        let mut budget = MAX_BATCH;
        let teams = self
            .pages(auth, TEAMS, json!({}), "teams", &mut budget)
            .await?;
        let projects = self
            .pages(auth, PROJECTS, json!({}), "projects", &mut budget)
            .await?;
        let states = self
            .pages(auth, STATES, json!({}), "workflowStates", &mut budget)
            .await?;
        let mut containers = Vec::new();
        for (kind, rows) in [("team", teams), ("project", projects)] {
            for row in rows {
                let id = field(&row, "id")?;
                let team_ids = if kind == "team" {
                    vec![id.clone()]
                } else {
                    array(&row["teams"]["nodes"])?
                        .iter()
                        .map(|t| field(t, "id"))
                        .collect::<Result<Vec<_>>>()?
                };
                let states = states
                    .iter()
                    .filter(|s| team_ids.iter().any(|t| s["team"]["id"] == *t))
                    .map(state)
                    .collect::<Result<_>>()?;
                containers.push(TrackerContainer {
                    parents: vec![],
                    id,
                    name: field(&row, "name")?,
                    kind: kind.into(),
                    workspace_id: workspace.id.clone(),
                    states,
                });
            }
        }
        Ok(containers)
    }

    async fn pull_changes(
        &self,
        auth: &TrackerAuth,
        scope: &TrackerPullScope,
        cursor: Option<&str>,
    ) -> Result<TrackerPullBatch> {
        let mut high = watermark(cursor)?;
        let since = jiff::Timestamp::from_millisecond(high)
            .map_err(|_| TrackerError::Invalid)?
            .to_string();
        let mut filters = Vec::new();
        for kind in ["team", "project"] {
            let ids: Vec<_> = scope
                .containers
                .iter()
                .filter(|(k, _)| k == kind)
                .map(|(_, id)| id)
                .collect();
            if !ids.is_empty() {
                filters.push(json!({(kind):{"id":{"in":ids}}}))
            }
        }
        if filters.is_empty() {
            return Err(TrackerError::Invalid);
        }
        let vars = json!({"filter":{"updatedAt":{"gte":since},"or":filters}});
        let mut budget = MAX_BATCH;
        let mut tickets = Vec::new();
        for issue in self
            .pages(auth, ISSUES, vars, "issues", &mut budget)
            .await?
        {
            let Some(container_id) = ["project", "team"].into_iter().find_map(|kind| {
                let id = issue[kind]["id"].as_str()?;
                scope
                    .containers
                    .iter()
                    .find(|(k, i)| k == kind && i == id)
                    .map(|(_, id)| id.clone())
            }) else {
                continue;
            };
            let updated_at = field(&issue, "updatedAt")?
                .parse::<jiff::Timestamp>()
                .map_err(|_| TrackerError::Invalid)?
                .as_millisecond();
            high = high.max(updated_at);
            let comments = array(&issue["comments"]["nodes"])?
                .iter()
                .rev()
                .map(|c| {
                    Ok(TrackerComment {
                        id: field(c, "id")?,
                        body: c["body"].as_str().ok_or(TrackerError::Invalid)?.into(),
                    })
                })
                .collect::<Result<_>>()?;
            tickets.push(TrackerTicket {
                id: field(&issue, "id")?,
                key: field(&issue, "identifier")?,
                url: issue_url(&issue)?,
                container_id,
                title: issue["title"].as_str().ok_or(TrackerError::Invalid)?.into(),
                description: issue["description"].as_str().unwrap_or_default().into(),
                priority: priority(&issue["priority"]),
                state: state(&issue["state"])?,
                updated_at,
                comments,
            });
        }
        Ok(TrackerPullBatch {
            tickets,
            cursor: high.to_string(),
        })
    }

    async fn push_status(
        &self,
        auth: &TrackerAuth,
        external_id: &str,
        state: &TrackerTargetState,
    ) -> Result<TrackerPushReceipt> {
        let mut budget = MAX_BODY;
        let data = self
            .query(
                auth,
                "mutation Status($id:String!,$stateId:String!){issueUpdate(id:$id,input:{stateId:$stateId}){success issue{updatedAt}}}",
                json!({"id":external_id,"stateId":state.id}),
                &mut budget,
            )
            .await?;
        if data["issueUpdate"]["success"] != true {
            return Err(TrackerError::Invalid);
        }
        Ok(TrackerPushReceipt {
            external_updated_at: data["issueUpdate"]["issue"]["updatedAt"]
                .as_str()
                .and_then(|s| s.parse::<jiff::Timestamp>().ok())
                .map(|t| t.as_millisecond()),
            external_comment_id: None,
        })
    }

    async fn push_comment(
        &self,
        auth: &TrackerAuth,
        external_id: &str,
        body: &str,
    ) -> Result<TrackerPushReceipt> {
        let mut budget = MAX_BODY;
        let data = self
            .query(
                auth,
                "mutation Comment($issueId:String!,$body:String!){commentCreate(input:{issueId:$issueId,body:$body}){success comment{id}}}",
                json!({"issueId":external_id,"body":body}),
                &mut budget,
            )
            .await?;
        if data["commentCreate"]["success"] != true {
            return Err(TrackerError::Invalid);
        }
        Ok(TrackerPushReceipt {
            external_updated_at: None,
            external_comment_id: Some(field(&data["commentCreate"]["comment"], "id")?),
        })
    }
}
