//! The upgrade keeps the history on the computer, even with no company or connected tool.

mod common;

use common::TestServer;
use serde_json::json;
use zerohead_core::{
    AdapterKind, AttachmentId, AttachmentKind, ErrorCode, StandaloneChatMessageStatus,
};
use zerohead_store::{
    NewStandaloneChat, NewStandaloneChatAttachment, StandaloneChatFinish, StandaloneChatPatch,
};

#[tokio::test]
async fn read_an_archived_chat_and_its_file_then_delete_both() {
    let server = TestServer::start_unconnected().await;
    let store = server.server.store();
    // Seed like an older install. The new app never needs the old write methods.
    let chat = store
        .create_standalone_chat(NewStandaloneChat {
            title: "Trip".into(),
            adapter: AdapterKind::ClaudeCode,
            model: None,
            effort: None,
            company_id: None,
        })
        .unwrap();
    let (_, _, reply, _) = store
        .begin_standalone_chat_turn(&chat.id, "Where?", None)
        .unwrap();
    store
        .finish_standalone_chat_turn(
            &chat.id,
            &reply.id,
            StandaloneChatFinish {
                content: "North".into(),
                status: StandaloneChatMessageStatus::Complete,
                error: None,
                input_tokens: None,
                output_tokens: None,
                cost_e7: None,
            },
        )
        .unwrap();
    let dir = store.standalone_chat_attachments_dir(&chat.id).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("map.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let id = AttachmentId::new();
    store
        .insert_standalone_chat_attachment(NewStandaloneChatAttachment {
            id: id.clone(),
            chat_id: chat.id.clone(),
            message_id: reply.id,
            kind: AttachmentKind::Image,
            title: "Map".into(),
            caption: None,
            mime_type: Some("image/png".into()),
            file_name: Some("map.png".into()),
            bytes: Some(8),
            sha256: None,
            url: None,
        })
        .unwrap();
    store
        .update_standalone_chat(
            &chat.id,
            StandaloneChatPatch {
                archived: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

    let mut client = server.client().await;
    let all = json!({"include_archived":true});
    let one = json!({"chat_id":chat.id});
    let file = json!({"chat_id":chat.id, "attachment_id":id});
    let list = client.ok("standalone_chat.list", all.clone()).await;
    assert_eq!(list["chats"][0]["id"], chat.id.as_str());
    let data = client.ok("standalone_chat.get", one.clone()).await;
    assert_eq!(data["messages"][0]["content"], "Where?");
    assert_eq!(data["messages"][1]["content"], "North");
    let cards = client.ok("standalone_chat.ui_blocks", one.clone()).await;
    assert_eq!(cards, json!([]));
    let files = client.ok("standalone_chat.attachments", one.clone()).await;
    assert_eq!(files["attachments"][0]["id"], id.as_str());
    let part = client.ok("attachments.read", file.clone()).await;
    assert_eq!(part["data_base64"], "iVBORw0KGgo=");
    let deleted = client.ok("standalone_chat.delete", one.clone()).await;
    assert_eq!(deleted["deleted"], true);
    assert!(!dir.exists());
    assert_eq!(
        client.ok("standalone_chat.list", all).await["chats"],
        json!([])
    );
    assert_eq!(
        client
            .call("standalone_chat.get", one)
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        client
            .call("attachments.read", file)
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    server.stop().await;
}

#[tokio::test]
async fn old_apps_get_the_same_refusal_without_changing_history() {
    let server = TestServer::start_unconnected().await;
    let store = server.server.store();
    let chat = store
        .create_standalone_chat(NewStandaloneChat {
            title: "Saved".into(),
            adapter: AdapterKind::ClaudeCode,
            model: None,
            effort: None,
            company_id: None,
        })
        .unwrap();
    let mut client = server.client().await;
    let all = json!({"include_archived":true});
    let one = json!({"chat_id":chat.id});
    let list = client.ok("standalone_chat.list", all.clone()).await;
    let saved = client.ok("standalone_chat.get", one.clone()).await;
    for (method, params) in [
        (
            "standalone_chat.create",
            json!({"adapter":"pi","initial_message":"/cost"}),
        ),
        // Retry resends the original content through send.
        (
            "standalone_chat.send",
            json!({"chat_id":chat.id,"content":"Try again"}),
        ),
        (
            "standalone_chat.send",
            json!({"chat_id":chat.id,"content":"/compact"}),
        ),
        (
            "standalone_chat.update",
            json!({"chat_id":chat.id,"model":"opus"}),
        ),
        (
            "standalone_chat.update",
            json!({"chat_id":chat.id,"title":"Changed"}),
        ),
        (
            "standalone_chat.update",
            json!({"chat_id":chat.id,"archived":true}),
        ),
        (
            "standalone_chat.resolve_ui_block",
            json!({"chat_id":chat.id,"block_id":"card","action":"dismiss"}),
        ),
        (
            "slash.execute",
            json!({"surface":"chat","chat_id":chat.id,"input":"/new"}),
        ),
        (
            "slash.execute",
            json!({"surface":"chat","chat_id":chat.id,"input":"/compact"}),
        ),
        ("slash.execute", json!({"surface":"chat","input":"/skills"})),
        (
            "attachments.upload_start",
            json!({"chat_id":chat.id,"kind":"image","total_bytes":8}),
        ),
        (
            "operator.promote",
            json!({"company_id":"other","session_id":"expired"}),
        ),
    ] {
        let error = client.call(method, params).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict, "{method}");
        assert_eq!(
            error.message, "This chat can be read. Go on with a bot in Chats.",
            "{method}"
        );
        assert_eq!(
            client.ok("standalone_chat.list", all.clone()).await,
            list,
            "{method}"
        );
        assert_eq!(
            client.ok("standalone_chat.get", one.clone()).await,
            saved,
            "{method}"
        );
    }
    assert_eq!(
        client.ok("standalone_chat.ui_blocks", one.clone()).await,
        json!([])
    );
    assert_eq!(
        client.ok("standalone_chat.attachments", one).await["attachments"],
        json!([])
    );
    server.stop().await;
}
