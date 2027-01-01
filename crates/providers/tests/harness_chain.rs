//! Real HTTP clients sharing a model ID, with a sampled local observation
//! sink. The server records every attempt, including any accidental retry.
use std::{sync::Arc, time::Duration};

use {
    anyhow::{Context, Result, bail},
    axum::{
        Json, Router,
        extract::Path,
        http::{StatusCode, header},
        response::IntoResponse,
        routing::post,
    },
    moltis_agents::{
        model::{ChatMessage, LlmProvider, ToolCall, UserContent},
        provider_chain::ProviderCircuits,
        runner::run_agent_loop_streaming,
        tool_registry::ToolRegistry,
    },
    moltis_observability::{
        Event, Level, ObservationKind, ObservationSink, clear_global_sink, set_global_sink,
    },
    moltis_providers::{ModelCapabilities, ModelInfo, ProviderRegistry, openai::OpenAiProvider},
    serde_json::{Value, json},
    tokio::{net::TcpListener, sync::mpsc, time::timeout},
};

struct Generations(mpsc::UnboundedSender<(String, Level)>);

#[async_trait::async_trait]
impl ObservationSink for Generations {
    fn name(&self) -> &str {
        "local-attempts"
    }

    fn record(&self, event: Event) {
        if let Event::ObservationEnd(row) = event
            && row.kind == ObservationKind::Generation
        {
            let _ = self.0.send((row.name, row.level));
        }
    }

    async fn flush(&self, _: Duration) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn concrete_destinations_keep_attempts_and_cooldowns_separate() -> Result<()> {
    let root = tempfile::tempdir()?;
    moltis_config::set_config_dir(root.path().to_owned());
    moltis_config::set_data_dir(root.path().to_owned());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (tx, mut requests) = mpsc::unbounded_channel();
    let router = Router::new().route(
        "/{route}/v1/chat/completions",
        post(move |Path(route): Path<String>, Json(body): Json<Value>| async move {
            let _ = tx.send(route.clone());
            assert_eq!(body["model"], "same");
            if route=="returning" {
                if body["messages"].as_array().is_some_and(|m|m.len()==1) {
                    return (StatusCode::UNAUTHORIZED,"rejected").into_response();
                }
                assert!(!body.to_string().contains("private-wire-id"));
                assert_eq!(body["messages"][1]["tool_calls"][0]["id"],body["messages"][2]["tool_call_id"]);
                assert!(body["messages"][2]["tool_call_id"].is_string());
            }
            match route.as_str() {
                "busy" => (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "120")], "rate limit").into_response(),
                "lost" => (StatusCode::BAD_GATEWAY, "HTTP 429: context_length_exceeded").into_response(),
                _ if body["stream"] == true => {
                    let frame = json!({"choices":[{"delta":{"content":"answered"},"finish_reason":"stop"}]});
                    ([(header::CONTENT_TYPE, "text/event-stream")], format!("data: {frame}\n\ndata: [DONE]\n\n")).into_response()
                }
                _ => Json(json!({"choices":[{"message":{"role":"assistant","content":"answered"},"finish_reason":"stop"}]})).into_response(),
            }
        }),
    );
    let provider = |route: &str, name: &str| -> Arc<dyn LlmProvider> {
        Arc::new(OpenAiProvider::new_with_name(
            secrecy::Secret::new("fixture".into()),
            "same".into(),
            format!("http://{address}/{route}/v1"),
            name.into(),
        ))
    };
    let client = async {
        let circuits = ProviderCircuits::default();
        let busy = provider("busy", "first");
        let backup = provider("available", "second");
        let chain = Arc::new(circuits.chain(vec![busy.clone(), backup.clone()]));
        let (events, mut generations) = mpsc::unbounded_channel();
        set_global_sink(Arc::new(Generations(events)));
        let result = run_agent_loop_streaming(
            chain.clone(),
            &ToolRegistry::new(),
            "Test",
            &UserContent::text("once"),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .await;
        clear_global_sink();
        assert_eq!(result?.text, "answered");
        assert_eq!(chain.active_destination(), ("second", "same"));
        assert_eq!(requests.try_recv()?, "busy");
        assert_eq!(requests.try_recv()?, "available");
        assert_eq!(generations.try_recv()?, ("first/same".into(), Level::Error));
        assert_eq!(
            generations.try_recv()?,
            ("second/same".into(), Level::Default)
        );
        assert!(generations.try_recv().is_err());

        let prompt = [ChatMessage::user("once")];
        let next = circuits.chain(vec![busy.clone(), backup.clone()]);
        next.complete(&prompt, &[]).await?;
        assert_eq!(requests.try_recv()?, "available");
        // Replacing a client must invalidate its old cooldown even if
        // the public instance and model names both stayed the same.
        let edited = circuits.chain(vec![provider("edited", "first"), backup.clone()]);
        edited.complete(&prompt, &[]).await?;
        assert_eq!(requests.try_recv()?, "edited");
        assert_eq!(edited.active_destination(), ("first", "same"));
        let fresh = ProviderCircuits::default().chain(vec![busy, backup.clone()]);
        fresh.complete(&prompt, &[]).await?;
        assert_eq!(requests.try_recv()?, "busy");
        assert_eq!(requests.try_recv()?, "available");
        // Each suffix lookup constructs a new variant. Even after the first
        // chain drops, Retry-After belongs to the registration across efforts.
        let mut registry = ProviderRegistry::empty();
        let info = ModelInfo {
            id: "same".into(),
            provider: "openai".into(),
            display_name: "same".into(),
            created_at: None,
            recommended: false,
            capabilities: ModelCapabilities::infer("same"),
        };
        registry.register(info.clone(), provider("busy", "openai"));
        for effort in ["high", "high", "low"] {
            let primary = registry
                .get(&format!("openai::same@reasoning-{effort}"))
                .context("registered variant")?;
            assert!(primary.reasoning_effort().is_some());
            circuits
                .chain(vec![primary, backup.clone()])
                .complete(&prompt, &[])
                .await?;
        }
        assert_eq!(requests.try_recv()?, "busy");
        for _ in 0..3 {
            assert_eq!(requests.try_recv()?, "available");
        }
        assert!(requests.try_recv().is_err());
        assert!(registry.unregister("openai::same"));
        registry.register(info, provider("edited", "openai"));
        let replacement = registry
            .get("openai::same@reasoning-high")
            .context("new client")?;
        circuits
            .chain(vec![replacement, backup.clone()])
            .complete(&prompt, &[])
            .await?;
        assert_eq!(requests.try_recv()?, "edited");
        let returning = circuits.chain(vec![provider("returning", "first"), backup.clone()]);
        returning.complete(&prompt, &[]).await?;
        assert_eq!(requests.try_recv()?, "returning");
        assert_eq!(requests.try_recv()?, "available");
        // The third request still includes the fallback's tool call even
        // though the second was answered by the original destination.
        let history = [
            ChatMessage::user("once"),
            ChatMessage::assistant_with_tools(None, vec![ToolCall {
                id: "private-wire-id".into(),
                name: "lookup".into(),
                arguments: json!({}),
                argument_diagnostic: None,
                metadata: None,
            }]),
            ChatMessage::tool("private-wire-id", "ok"),
        ];
        for _ in 0..2 {
            returning.complete(&history, &[]).await?;
            assert_eq!(requests.try_recv()?, "returning");
        }
        let failed = circuits.chain(vec![provider("lost", "first"), backup]);
        assert!(failed.complete(&prompt, &[]).await.is_err());
        assert_eq!(requests.try_recv()?, "lost");
        assert!(requests.try_recv().is_err());
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        r=axum::serve(listener,router).into_future()=>bail!("unexpected fixture exit {r:?}"),
        r=timeout(Duration::from_secs(10),client)=>r?,
    }
}

#[tokio::test]
async fn private_history_requires_the_same_client_even_with_identical_names() -> Result<()> {
    use {
        anyhow::Context,
        moltis_agents::{model::ReasoningEffort, provider_chain::destination_history},
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let client = |key: &str, path: &str| {
        Arc::new(
            OpenAiProvider::new_with_name(
                secrecy::Secret::new(key.into()),
                "same".into(),
                format!("http://{addr}/{path}/v1"),
                "custom-same".into(),
            )
            .with_reasoning_content(true),
        )
    };
    let primary = client("fixture-a", "one");
    let scope = primary.history_scope().context("missing scope")?;
    let legacy = [
        json!({"role":"assistant","model":"same","provider":"custom-same","tool_calls":[{
            "id":"private-call", "thought_signature":"private-signature",
            "function":{"name":"read","arguments":"{\"path\":\"file\",}"}
        }]}),
        json!({"role":"tool_result","tool_call_id":"private-call","reasoning":"private-tool","result":"ok"}),
        json!({"role":"assistant","model":"same","provider":"custom-same","reasoning":"private-answer","content":"visible"}),
    ];
    let mut rows = legacy.clone();
    for row in &mut rows {
        scope.stamp(row);
    }
    let serialized = serde_json::to_string(&rows)?;
    assert!(!serialized.contains("fixture-a"));
    let saved: Vec<Value> = serde_json::from_str(&serialized)?;
    let check = |provider: &dyn LlmProvider, history: &[Value], trusted: bool| -> Result<()> {
        let messages = destination_history(provider, history, 256);
        let [
            ChatMessage::Assistant {
                reasoning,
                tool_calls,
                ..
            },
            ChatMessage::Tool {
                tool_call_id,
                content,
            },
            ChatMessage::Assistant {
                reasoning: answer,
                content: Some(text),
                ..
            },
        ] = messages.as_slice()
        else {
            bail!("lost visible history");
        };
        let [call] = tool_calls.as_slice() else {
            bail!("missing call")
        };
        assert_eq!(call.id == "private-call", trusted);
        assert_eq!(&call.id, tool_call_id);
        assert_eq!(call.arguments, json!({"path":"file"}));
        assert_eq!(call.argument_diagnostic.is_some(), trusted);
        assert_eq!(call.metadata.is_some(), trusted);
        assert_eq!(reasoning.as_deref(), trusted.then_some("private-tool"));
        assert_eq!(answer.as_deref(), trusted.then_some("private-answer"));
        assert_eq!(content, "ok");
        assert_eq!(text, "visible");
        Ok(())
    };
    check(primary.as_ref(), &saved, true)?;
    check(primary.as_ref(), &legacy, false)?;
    let fork = primary
        .clone()
        .with_reasoning_effort(ReasoningEffort::High)
        .context("missing fork")?;
    check(fork.as_ref(), &saved, true)?;
    let chain =
        ProviderCircuits::default().chain(vec![primary.clone(), client("fixture-b", "two")]);
    check(&chain, &saved, true)?;
    for replacement in [
        client("fixture-b", "one"),
        client("fixture-a", "two"),
        client("fixture-a", "one"),
    ] {
        check(replacement.as_ref(), &saved, false)?;
    }
    // Keep the endpoint and names fixed and change only the synthetic
    // account. Check the bytes leaving the real client for both accounts.
    let (tx, mut rx) = mpsc::unbounded_channel();
    let router = Router::new().route("/one/v1/chat/completions",
        post(move |headers: http::HeaderMap, Json(body): Json<Value>| async move {
            let _ = tx.send((headers[header::AUTHORIZATION].clone(),body));
            Json(json!({"choices":[{"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}))
        }));
    let drive = async {
        for (provider, trusted) in [(primary.clone(), true), (client("fixture-b", "one"), false)] {
            let history = destination_history(provider.as_ref(), &saved, 256);
            provider.complete(&history, &[]).await?;
            let (auth, body) = rx.try_recv()?;
            assert_eq!(
                auth,
                if trusted {
                    "Bearer fixture-a"
                } else {
                    "Bearer fixture-b"
                }
            );
            let wire = body.to_string();
            for private in ["private-call", "private-signature", "private-tool"] {
                assert_eq!(
                    wire.contains(private),
                    trusted,
                    "unexpected replay of {private}"
                );
            }
            assert!(!wire.contains("_moltis_history_scope"));
            let messages = &body["messages"];
            assert_eq!(
                messages[0]["tool_calls"][0]["id"],
                messages[1]["tool_call_id"]
            );
            assert_eq!(messages[1]["content"], "ok");
            assert_eq!(messages[2]["content"], "visible");
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        r=axum::serve(listener,router).into_future()=>bail!("unexpected fixture exit {r:?}"),
        r=timeout(Duration::from_secs(10),drive)=>r??,
    }
    // A result with the right wire ID cannot restore a different account's
    // reasoning. The surrounding verified calls must remain intact.
    let mut mixed = saved.clone();
    mixed[1] = legacy[1].clone();
    let messages = destination_history(primary.as_ref(), &mixed, 256);
    assert!(
        matches!(&messages[0], ChatMessage::Assistant {reasoning:None, tool_calls, ..} if tool_calls[0].metadata.is_some())
    );
    let mut collision = saved;
    collision[0]["tool_calls"][0]["id"] = "call_moltis_1".into();
    collision[1]["tool_call_id"] = "call_moltis_1".into();
    collision.extend(legacy);
    let messages = destination_history(primary.as_ref(), &collision, 256);
    assert!(
        matches!(&messages[1], ChatMessage::Tool {tool_call_id, ..} if tool_call_id == "call_moltis_1")
    );
    assert!(
        matches!(&messages[4], ChatMessage::Tool {tool_call_id, ..} if tool_call_id != "call_moltis_1" && tool_call_id != "private-call")
    );
    Ok(())
}

#[test]
fn immutable_tool_clients_keep_scope_only_across_reasoning_forks() -> Result<()> {
    use {
        anyhow::Context,
        moltis_agents::model::ReasoningEffort,
        moltis_providers::{anthropic::AnthropicProvider, opencode_zen::ZenProvider},
    };
    let key = || secrecy::Secret::new("fixture".into());
    let clients: Vec<Arc<dyn LlmProvider>> = vec![
        Arc::new(AnthropicProvider::new(
            key(),
            "claude".into(),
            "http://127.0.0.1".into(),
        )),
        Arc::new(ZenProvider::new(
            key(),
            "claude-model".into(),
            "http://127.0.0.1/v1".into(),
            Default::default(),
            Default::default(),
        )),
        #[cfg(feature = "provider-kimi-code")]
        Arc::new(
            moltis_providers::kimi_code::KimiCodeProvider::new_with_api_key(
                key(),
                "kimi".into(),
                "http://127.0.0.1".into(),
            ),
        ),
    ];
    let mut scopes = Vec::new();
    for client in clients {
        let scope = client.history_scope().context("unscoped static client")?;
        assert!(!scopes.contains(&scope));
        scopes.push(scope);
        let fork = client
            .with_reasoning_effort(ReasoningEffort::High)
            .context("missing reasoning variant")?;
        assert_eq!(fork.history_scope(), Some(scope));
    }
    #[cfg(feature = "provider-kimi-code")]
    assert!(
        moltis_providers::kimi_code::KimiCodeProvider::new("kimi".into())
            .history_scope()
            .is_none()
    );
    Ok(())
}
