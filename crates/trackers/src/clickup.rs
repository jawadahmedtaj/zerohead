//! ClickUp REST v2. Only validated single path segments enter URLs.
use super::*;
use serde_json::json;

pub struct ClickUp(Transport);

impl Default for ClickUp {
    fn default() -> Self {
        Self(Transport::new("https://api.clickup.com/api/v2"))
    }
}

fn segment(id: &str) -> Result<&str> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(TrackerError::Invalid);
    }
    Ok(id)
}

fn state(v: &Value) -> Result<TrackerTargetState> {
    let name = field(v, "status")?;
    Ok(TrackerTargetState {
        id: field(v, "id").unwrap_or_else(|_| name.clone()),
        name,
        state_type: v["type"].as_str().map(str::to_owned),
    })
}

impl ClickUp {
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(base: &str) -> Self {
        Self(Transport::new(base))
    }

    async fn get(&self, auth: &TrackerAuth, path: &str, budget: &mut usize) -> Result<Value> {
        self.0
            .send(auth, self.0.request(http::Method::GET, path)?, budget)
            .await
    }

    async fn lists(
        &self,
        auth: &TrackerAuth,
        parents: &[TrackerParent],
        parent: &str,
        budget: &mut usize,
        containers: &mut Vec<TrackerContainer>,
    ) -> Result<()> {
        let lists = self.get(auth, &format!("{parent}/list"), budget).await?;
        for list in array(&lists["lists"])? {
            let id = field(list, "id")?;
            let details = if list["statuses"].is_array() {
                list
            } else {
                &self
                    .get(auth, &format!("/list/{}", segment(&id)?), budget)
                    .await?
            };
            let states = array(&details["statuses"])?
                .iter()
                .map(state)
                .collect::<Result<_>>()?;
            containers.push(TrackerContainer {
                id,
                name: field(list, "name")?,
                kind: "list".into(),
                workspace_id: parents[0].id.clone(),
                parents: parents.to_vec(),
                states,
            });
        }
        Ok(())
    }

    async fn comments(
        &self,
        auth: &TrackerAuth,
        id: &str,
        budget: &mut usize,
    ) -> Result<Vec<TrackerComment>> {
        let path = format!("/task/{}/comment", segment(id)?);
        let mut url = path.clone();
        let mut comments = Vec::new();
        for _ in 0..MAX_PAGES {
            let data = self.get(auth, &url, budget).await?;
            let page = array(&data["comments"])?;
            for comment in page {
                if let Some(body) = comment["comment_text"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                {
                    comments.push(TrackerComment {
                        id: field(comment, "id")?,
                        body: body.into(),
                    });
                }
            }
            if page.len() < 25 {
                comments.reverse();
                return Ok(comments);
            }
            let last = &page[page.len() - 1];
            let date = field(last, "date")?
                .parse::<i64>()
                .map_err(|_| TrackerError::Invalid)?;
            url = format!(
                "{path}?start={date}&start_id={}",
                segment(&field(last, "id")?)?
            );
        }
        Err(TrackerError::Limit)
    }
}

#[async_trait]
impl TrackerProvider for ClickUp {
    fn kind(&self) -> TrackerKind {
        TrackerKind::ClickUp
    }

    async fn test_connection(&self, auth: &TrackerAuth) -> Result<TrackerWorkspaceInfo> {
        let mut budget = MAX_BODY;
        let data = self.get(auth, "/team", &mut budget).await?;
        let team = array(&data["teams"])?
            .first()
            .ok_or(TrackerError::Invalid)?;
        let viewer = self.get(auth, "/user", &mut budget).await?;
        Ok(TrackerWorkspaceInfo {
            viewer_label: field(&viewer["user"], "username")
                .or_else(|_| field(&viewer["user"], "id"))
                .ok(),
            id: field(team, "id")?,
            name: field(team, "name")?,
        })
    }

    async fn discover_containers(&self, auth: &TrackerAuth) -> Result<Vec<TrackerContainer>> {
        let mut budget = MAX_BATCH;
        let teams = self.get(auth, "/team", &mut budget).await?;
        let mut containers = Vec::new();
        for team in array(&teams["teams"])? {
            let workspace = field(team, "id")?;
            let spaces = self
                .get(
                    auth,
                    &format!("/team/{}/space", segment(&workspace)?),
                    &mut budget,
                )
                .await?;
            for space in array(&spaces["spaces"])? {
                let location = |v: &Value| -> Result<TrackerParent> {
                    let id = field(v, "id")?;
                    Ok(TrackerParent {
                        name: field(v, "name").unwrap_or_else(|_| id.clone()),
                        id,
                    })
                };
                let mut parents = vec![location(team)?, location(space)?];
                let parent = format!("/space/{}", segment(&field(space, "id")?)?);
                let folders = self
                    .get(auth, &format!("{parent}/folder"), &mut budget)
                    .await?;
                for folder in array(&folders["folders"])? {
                    let path = format!("/folder/{}", segment(&field(folder, "id")?)?);
                    parents.push(location(folder)?);
                    self.lists(auth, &parents, &path, &mut budget, &mut containers)
                        .await?;
                    parents.pop();
                }
                self.lists(auth, &parents, &parent, &mut budget, &mut containers)
                    .await?;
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
        // Include ties at the watermark even though the API comparison is exclusive.
        let since = high.saturating_sub(1).max(0);
        let mut budget = MAX_BATCH;
        let mut tickets = Vec::new();
        for (kind, list) in &scope.containers {
            if kind != "list" {
                return Err(TrackerError::Invalid);
            }
            let list = segment(list)?;
            for page in 0..MAX_PAGES {
                let path = format!(
                    "/list/{list}/task?date_updated_gt={since}&include_closed=true&page={page}"
                );
                let data = self.get(auth, &path, &mut budget).await?;
                let tasks = array(&data["tasks"])?;
                for task in tasks {
                    let id = field(task, "id")?;
                    let updated_at = field(task, "date_updated")?
                        .parse::<i64>()
                        .map_err(|_| TrackerError::Invalid)?;
                    high = high.max(updated_at);
                    let comments = self.comments(auth, &id, &mut budget).await?;
                    tickets.push(TrackerTicket {
                        key: field(task, "custom_id").unwrap_or_else(|_| id.clone()),
                        id,
                        url: issue_url(task)?,
                        container_id: list.into(),
                        title: task["name"].as_str().ok_or(TrackerError::Invalid)?.into(),
                        description: task["description"]
                            .as_str()
                            .or_else(|| task["text_content"].as_str())
                            .unwrap_or_default()
                            .into(),
                        priority: priority(&task["priority"]["id"]),
                        state: state(&task["status"])?,
                        updated_at,
                        comments,
                    });
                }
                if data["last_page"].as_bool().unwrap_or(tasks.len() < 100) {
                    break;
                }
                if page + 1 == MAX_PAGES {
                    return Err(TrackerError::Limit);
                }
            }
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
        let req = self
            .0
            .request(
                http::Method::PUT,
                &format!("/task/{}", segment(external_id)?),
            )?
            .json(&json!({"status":state.name}));
        let task = self.0.send(auth, req, &mut budget).await?;
        if field(&task, "id")? != external_id {
            return Err(TrackerError::Invalid);
        }
        Ok(TrackerPushReceipt {
            external_updated_at: field(&task, "date_updated")
                .ok()
                .and_then(|s| s.parse().ok()),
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
        let req = self
            .0
            .request(
                http::Method::POST,
                &format!("/task/{}/comment", segment(external_id)?),
            )?
            .json(&json!({"comment_text":body,"notify_all":false}));
        let data = self.0.send(auth, req, &mut budget).await?;
        Ok(TrackerPushReceipt {
            external_updated_at: None,
            external_comment_id: Some(field(&data, "id")?),
        })
    }
}
