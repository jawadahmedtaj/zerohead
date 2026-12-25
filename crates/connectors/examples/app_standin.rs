//! The stand-in for the apps zerohead signs in to, as a program, for the browser test. It prints
//! `LISTENING <address>` and `CONTROL <address>` and runs until it is killed. A `POST` to a path
//! of the second address makes the app do something. Nothing here contacts a real app.

#[path = "../tests/app_standin/mod.rs"]
mod app_standin;
#[path = "../tests/standin/mod.rs"]
mod standin;

use std::io::Write;
use std::sync::Arc;

use app_standin::{AppStandin, Faults};
use axum::Router;
use axum::routing::post;
use serde_json::Value;
use standin::hinted;

fn tools(more: bool) -> Vec<Value> {
    let mut tools = vec![
        hinted("list_issues", true),
        hinted("get_project", true),
        hinted("save_issue", false),
    ];
    if more {
        tools.push(hinted("read_everything", true));
    }
    tools
}

#[tokio::main]
async fn main() {
    let app = Arc::new(AppStandin::start(tools(false)).await);
    let control = Router::new()
        .route(
            "/add-a-tool",
            post({
                let app = app.clone();
                async move || app.mcp().set_tools(tools(true))
            }),
        )
        // The owner removed zerohead in the app's own settings.
        .route(
            "/sign-out",
            post({
                let app = app.clone();
                async move || {
                    app.forget_access();
                    app.fault(|faults| faults.refuse_renewal = true);
                }
            }),
        )
        .route(
            "/be-well",
            post({
                let app = app.clone();
                async move || app.fault(|faults| *faults = Faults::default())
            }),
        )
        .route(
            "/renewable",
            post({
                let app = app.clone();
                async move || app.renewable().to_string()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("LISTENING {}", app.url);
    println!("CONTROL http://{}", listener.local_addr().unwrap());
    let _ = std::io::stdout().flush();
    axum::serve(listener, control).await.unwrap();
}
