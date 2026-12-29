use super::{wire::Decoder, *};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

fn config(base: &str) -> Config {
    Config {
        structured: false,
        reasoning_effort: None,
        max_output_tokens: None,
        request_timeout: crate::model::default_request_timeout(),
        base_url: base.into(),
        model: "fixture".into(),
    }
}

#[test]
fn endpoint_limits() {
    for base in [
        "http://remote.example",
        "https://secret@example.com",
        "https://example.com/?token=x",
        "file:///tmp",
    ] {
        assert!(config(base).endpoint().is_err());
    }
    assert_eq!(
        config("http://127.0.0.1:9090/v1/")
            .endpoint()
            .unwrap()
            .as_str(),
        "http://127.0.0.1:9090/v1/chat/completions"
    );
}

fn stream() -> String {
    let frames = [
        json!({"choices":[{"delta":{"reasoning_content":"private-state","content":"看一下。"}}]}),
        json!({"choices":[{"delta":{"tool_calls":[
            {"id":"a","index":0,"function":{"name":"read","arguments":"{\"pa"}},
            {"id":"b","index":1,"function":{"name":"list","arguments":"{"}}
        ]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[
            {"index":1,"function":{"arguments":"}"}},
            {"index":0,"function":{"arguments":"th\":\"🧪\"}"}}
        ]},"finish_reason":"tool_calls"}]}),
        json!({"choices":[],"usage":{"prompt_tokens":83,"completion_tokens":22,"prompt_cache_hit_tokens":8}}),
    ];
    let mut s = String::from(": heartbeat\r\n\r\n");
    for frame in frames {
        s.push_str(&format!("data: {frame}\r\n\r\n"));
    }
    s.push_str("data:[DONE]\n\n");
    s
}

#[test]
fn arbitrary_chunking_and_interleaved_tool_arguments() -> Result<()> {
    let bytes = stream();
    for size in [1, 2, 3, 9, 20, bytes.len()] {
        let mut decoder = Decoder::default();
        let mut shown = String::new();
        for chunk in bytes.as_bytes().chunks(size) {
            decoder.push(chunk, &mut |s| shown.push_str(s))?;
        }
        let response = decoder.finish(true)?;
        assert_eq!(shown, "看一下。");
        assert_eq!(response.calls[0].arguments, r#"{"path":"🧪"}"#);
        assert_eq!(response.calls[1].arguments, "{}");
        assert_eq!(response.message()["reasoning_content"], "private-state");
        assert_eq!(response.usage.unwrap().cached_tokens, 8);
    }
    Ok(())
}

#[test]
fn partial_frames_are_never_actions() -> Result<()> {
    let mut decoder = Decoder::default();
    decoder.push(
        stream().split("data:[DONE]").next().unwrap().as_bytes(),
        &mut |_| {},
    )?;
    assert!(decoder.finish(true).err().unwrap().is::<Transient>());
    for (reason, args) in [
        ("length", "{}"),
        ("tool_calls", "{"),
        ("content_filter", "{}"),
    ] {
        let mut decoder = Decoder::default();
        let body = json!({"choices":[{"message":{"tool_calls":[
            {"id":"one","function":{"name":"check","arguments":"{}"}},
            {"id":"two","function":{"name":"list","arguments":args}}
        ]},"finish_reason":reason}]});
        decoder.json(&serde_json::to_vec(&body)?, &mut |_| {})?;
        assert!(decoder.finish(false).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn real_http_boundary_and_status_classification() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let server = thread::spawn(move || {
        for (status, kind, reply) in [
            ("429 Too Many Requests", "application/json", String::new()),
            (
                "401 Unauthorized",
                "application/json",
                "key-must-never-appear".into(),
            ),
            ("200 OK", "text/event-stream", stream()),
            (
                "200 OK",
                "application/json",
                json!({"choices":[{"message":{"content":"done"},"finish_reason":"stop"}]})
                    .to_string(),
            ),
        ] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&socket);
            let mut header = String::new();
            while !header.ends_with("\r\n\r\n") {
                assert!(request.read_line(&mut header).unwrap() > 0);
            }
            assert!(header.starts_with("POST /v1/chat/completions HTTP/1.1"));
            assert!(header.contains("Bearer fixture-secret"));
            let n = header
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut buf = vec![0; n];
            request.read_exact(&mut buf).unwrap();
            let data: Value = serde_json::from_slice(&buf).unwrap();
            assert_eq!(data["model"], "fixture");
            assert_eq!(data["tools"].as_array().unwrap().len(), 4);
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        }
    });
    let policy = Policy {
        focused: false,
        editable_lines: None,
        read_only: true,
        stop_on_pass: false,
        check: false,
    };
    let mut model = Chat::new(config(&base), Some("fixture-secret".into()))?;
    let transient = model
        .complete(&[], policy, &mut |_| {})
        .await
        .err()
        .unwrap();
    assert!(transient.is::<Transient>());
    let fatal = model
        .complete(&[], policy, &mut |_| {})
        .await
        .err()
        .unwrap();
    assert!(!fatal.is::<Transient>() && !fatal.to_string().contains("key-must"));
    assert_eq!(
        model.complete(&[], policy, &mut |_| {}).await?.calls.len(),
        2
    );
    assert_eq!(model.complete(&[], policy, &mut |_| {}).await?.text, "done");
    server.join().unwrap();
    Ok(())
}

#[test]
fn output_limit_is_explicit_and_uses_the_provider_field() -> Result<()> {
    for (url, key) in [
        ("http://127.0.0.1:1234/v1", "max_tokens"),
        ("https://api.deepseek.com", "max_tokens"),
        ("https://api.openai.com/v1", "max_completion_tokens"),
    ] {
        let mut config = config(url);
        let mut body = json!({});
        config.set_output_limit(&config.endpoint()?, &mut body);
        assert_eq!(body, json!({}));
        config.max_output_tokens = std::num::NonZeroU32::new(512);
        config.set_output_limit(&config.endpoint()?, &mut body);
        assert_eq!(body, json!({(key):512}));
    }
    Ok(())
}

#[tokio::test]
async fn outside_a_project_chat_sends_pairs_without_any_tool_access() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mut settings = config(&format!("http://{}", listener.local_addr()?));
    settings.structured = true;
    let server = thread::spawn(move || -> Result<()> {
        let (mut socket, _) = listener.accept()?;
        let mut reader = BufReader::new(&socket);
        let mut header = String::new();
        while !header.ends_with("\r\n\r\n") {
            ensure!(reader.read_line(&mut header)? > 0, "early EOF");
        }
        let size = header
            .lines()
            .find_map(|s| s.strip_prefix("content-length: "))
            .unwrap()
            .parse()?;
        let mut buf = vec![0; size];
        reader.read_exact(&mut buf)?;
        let data: Value = serde_json::from_slice(&buf)?;
        assert!(data.get("tools").is_none() && data.get("response_format").is_none());
        assert_eq!(data["messages"][1]["content"], "previous");
        assert_eq!(data["messages"][2]["role"], "assistant");
        assert_eq!(data["messages"][3]["content"], "new");
        let reply =
            json!({"choices":[{"message":{"content":"可以"},"finish_reason":"stop"}]}).to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )?;
        Ok(())
    });
    let mut history = crate::run::Dialogue::default();
    history.remember("previous", "answer");
    let mut streamed = String::new();
    let response = Chat::new(settings, None)?
        .talk(&history, "new", &mut |s| streamed.push_str(s))
        .await?;
    server.join().unwrap()?;
    assert_eq!(response.text, "可以");
    assert_eq!(response.text, streamed);
    Ok(())
}

#[tokio::test]
async fn discovery_respects_custom_base_and_sends_no_prompt() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config = config(&format!("http://{}/tenant/v1/", listener.local_addr()?));
    let server = thread::spawn(move || -> Result<()> {
        let (mut socket, _) = listener.accept()?;
        let mut header = String::new();
        let mut reader = BufReader::new(&socket);
        while !header.ends_with("\r\n\r\n") {
            ensure!(reader.read_line(&mut header)? > 0, "early EOF");
        }
        assert!(header.starts_with("GET /tenant/v1/models HTTP/1.1"));
        assert!(header.contains("Bearer fake"));
        let reply =
            json!({"data":[{"id":"beta"},{"id":"alpha"},{"id":"beta"},{"id":"\u{1b}malformed"}]})
                .to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )?;
        Ok(())
    });
    let ids = Chat::new(config, Some("fake".into()))?.models().await?;
    server.join().unwrap()?;
    assert_eq!(ids, ["alpha", "beta"]);
    Ok(())
}

#[test]
fn only_a_leading_thinking_block_is_suppressed_across_chunks() -> Result<()> {
    for (chunks, expected) in [
        (vec!["\n<", "/thin", "k>hello"], "hello"),
        (
            vec!["<think>", "not for display", "</th", "ink>", "answer"],
            "answer",
        ),
        (
            vec!["Use ", "<think>", " in the example"],
            "Use <think> in the example",
        ),
        (vec!["<th"], "<th"),
        (vec!["  <div>hello</div>"], "  <div>hello</div>"),
    ] {
        let mut decoder = Decoder::default();
        let mut shown = String::new();
        for (i, s) in chunks.iter().enumerate() {
            let reason = (i + 1 == chunks.len()).then_some("stop");
            let frame = json!({"choices":[{"delta":{"content":s},"finish_reason":reason}]});
            decoder.json(&serde_json::to_vec(&frame)?, &mut |s| shown.push_str(s))?;
        }
        assert_eq!(shown, expected);
        assert_eq!(decoder.finish(false)?.text, expected);
    }
    Ok(())
}
