//! 调用模型的测试：各协议的请求和响应、错误说明，以及经 `curl` 发送的请求内容不变。

use super::*;

fn endpoint(protocol: AiProtocol) -> Endpoint {
    Endpoint {
        protocol,
        provider_name: None,
        base_url: "https://example.com/v1".into(),
        model: "m".into(),
        context_window: None,
        effort: None,
        api_key: Some("k".into()),
        timeout: 30,
        stream_idle_timeout: Some(120),
        verify_certificate: true,
        headers: BTreeMap::new(),
        thinking: None,
    }
}

#[test]
fn the_endpoint_falls_back_to_the_official_address_and_needs_a_model() {
    let mut config = Config::default();
    assert_eq!(Endpoint::from_config(&config), None);
    config.ai_model = Some("m".into());
    config.ai_protocol = Some(AiProtocol::Messages);
    let endpoint = Endpoint::from_config(&config).unwrap();
    assert_eq!(endpoint.base_url, "https://api.anthropic.com/v1");
    config.ai_base_url = Some("http://localhost:11434/v1/".into());
    let endpoint = Endpoint::from_config(&config).unwrap();
    assert_eq!(endpoint.base_url, "http://localhost:11434/v1");
    config.ai_base_url = Some("api.example.com/v1".into());
    let endpoint = Endpoint::from_config(&config).unwrap();
    assert_eq!(endpoint.base_url, "https://api.example.com/v1");
    config.ai_base_url = None;
    assert_eq!(endpoint.timeout, Config::AI_TIMEOUT);
    assert_eq!(endpoint.stream_idle_timeout, Some(120));
    config.ai_timeout = Some(90);
    let legacy = Endpoint::from_config(&config).unwrap();
    assert_eq!(legacy.timeout, 90);
    assert_eq!(legacy.stream_idle_timeout, None);
    config.ai_stream_timeout = Some(150);
    let split = Endpoint::from_config(&config).unwrap();
    assert_eq!(split.timeout, 90);
    assert_eq!(split.stream_idle_timeout, Some(150));
}

/// 关闭证书验证只影响模型服务本身，不跳过代理的证书，也不跟随重定向；配置的请求头代替同名
/// 的内置请求头。
#[test]
fn certificate_checks_and_configured_headers_only_change_their_options() {
    let (config, problems) = Config::parse(
        r#"{"ai":{"model":"m","apiKey":"k","verifyCertificate":false,
            "headers":{"authorization":"Token t","X-Session":"s1"}}}"#,
    );
    assert!(problems.is_empty(), "{problems:?}");
    let mut endpoint = Endpoint::from_config(&config).unwrap();
    let options = curl_config(&endpoint, "S", "U");
    assert!(options.lines().any(|line| line == "insecure"));
    assert!(!options.contains("proxy-insecure"));
    assert!(!options.contains("location"));
    assert!(options.contains("header = \"authorization: Token t\""));
    assert!(!options.contains("Bearer"));
    assert!(options.contains("header = \"X-Session: s1\""));
    assert!(options.contains("header = \"Content-Type: application/json\""));

    endpoint.verify_certificate = true;
    assert!(!curl_config(&endpoint, "S", "U").contains("insecure"));
}

#[test]
fn chat_sends_every_message_in_order() {
    let messages = [
        ChatMessage::new("system", "S"),
        ChatMessage::new("user", "U1"),
        ChatMessage::new("assistant", "A1"),
        ChatMessage::new("user", "U2"),
    ];
    let (path, body) = chat_request_with(
        &endpoint(AiProtocol::ChatCompletions),
        &messages,
        &[],
        false,
    );
    assert_eq!(path, "/chat/completions");
    let json = body.compact();
    assert_eq!(
        json,
        concat!(
            r#"{"messages":[{"content":"S","role":"system"},"#,
            r#"{"content":"U1","role":"user"},"#,
            r#"{"content":"A1","role":"assistant"},"#,
            r#"{"content":"U2","role":"user"}],"model":"m"}"#
        )
    );
    let (_, body) = chat_request_with(&endpoint(AiProtocol::Messages), &messages, &[], false);
    let json = body.compact();
    assert!(json.contains(r#""system":"S""#));
    // Messages 协议把每轮正文写成内容块；角色仍在各条消息上，顺序不变。
    assert!(json.contains(r#""role":"assistant""#));
    for text in ["U1", "A1", "U2"] {
        assert!(json.contains(&format!(r#""text":"{text}""#)), "{json}");
    }
    assert!(json.find(r#""text":"U1""#).unwrap() < json.find(r#""text":"A1""#).unwrap());
    assert!(json.find(r#""text":"A1""#).unwrap() < json.find(r#""text":"U2""#).unwrap());
    // Responses 写成消息条目：系统/用户是 input_text，助手是 output_text，顺序不变。
    let (_, body) = chat_request_with(&endpoint(AiProtocol::Responses), &messages, &[], false);
    let json = body.compact();
    assert!(json.contains(r#""type":"input_text""#), "{json}");
    assert!(json.contains(r#""role":"assistant""#), "{json}");
    assert!(json.contains(r#""type":"output_text""#), "{json}");
    assert_eq!(
        body.get("input").unwrap().as_array().unwrap()[0]
            .get("role")
            .and_then(Json::as_str),
        Some("system")
    );
    assert!(json.contains(r#""text":"S""#));
    assert!(json.contains(r#""text":"U2""#));
    // Interactions 将系统指令和各轮原生步骤分别发送。
    let (_, body) = chat_request_with(&endpoint(AiProtocol::Interactions), &messages, &[], false);
    let json = body.compact();
    assert!(json.contains(r#""system_instruction":"S""#));
    assert!(json.contains(r#""text":"U2""#));
}

#[test]
fn each_protocol_has_its_path_body_and_key_header() {
    let body = |p| request(&endpoint(p), "S", "U").1.compact();
    assert_eq!(
        request(&endpoint(AiProtocol::ChatCompletions), "S", "U").0,
        "/chat/completions"
    );
    assert_eq!(
        body(AiProtocol::ChatCompletions),
        concat!(
            r#"{"messages":[{"content":"S","role":"system"},"#,
            r#"{"content":"U","role":"user"}],"model":"m"}"#
        )
    );
    assert_eq!(
        body(AiProtocol::Responses),
        r#"{"input":"U","instructions":"S","model":"m","store":false}"#
    );
    assert_eq!(
        body(AiProtocol::Messages),
        r#"{"max_tokens":8192,"messages":[{"content":"U","role":"user"}],"model":"m","system":"S"}"#
    );
    assert_eq!(
        body(AiProtocol::Interactions),
        r#"{"input":"U","model":"m","system_instruction":"S"}"#
    );

    // 设置了推理强度时按各协议的字段发送。
    for (protocol, field) in [
        (AiProtocol::ChatCompletions, r#""reasoning_effort":"low""#),
        (AiProtocol::Responses, r#""reasoning":{"effort":"low"}"#),
        (AiProtocol::Messages, r#""output_config":{"effort":"low"}"#),
        (
            AiProtocol::Interactions,
            r#""generation_config":{"thinking_level":"low"}"#,
        ),
    ] {
        let config = Config {
            ai_model: Some("m".into()),
            ai_protocol: Some(protocol),
            ai_reasoning_effort: Some(" low ".into()),
            ..Default::default()
        };
        let endpoint = Endpoint::from_config(&config).unwrap();
        let body = request(&endpoint, "S", "U").1.compact();
        assert!(body.contains(field), "{body}");
    }

    let names = |p| {
        headers(&endpoint(p))
            .into_iter()
            .map(|(n, _)| n)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(AiProtocol::Responses), ["Authorization"]);
    assert_eq!(
        names(AiProtocol::Messages),
        ["x-api-key", "anthropic-version"]
    );
    assert_eq!(names(AiProtocol::Interactions), ["x-goog-api-key"]);
    let keyless = Endpoint {
        api_key: None,
        ..endpoint(AiProtocol::ChatCompletions)
    };
    assert!(headers(&keyless).is_empty());
}

#[test]
fn the_text_is_read_from_each_protocol_reply() {
    let text = |p, json: &str| reply_text(p, &Json::parse(json).unwrap());
    let chat = r#"{"choices":[{"message":{"role":"assistant","content":"fix: a"}}]}"#;
    assert_eq!(
        text(AiProtocol::ChatCompletions, chat).as_deref(),
        Some("fix: a")
    );
    let parts = r#"{"choices":[{"message":{"content":[{"type":"text","text":"fix: "},
        {"type":"text","text":"a"}]}}]}"#;
    assert_eq!(
        text(AiProtocol::ChatCompletions, parts).as_deref(),
        Some("fix: a")
    );
    let responses = r#"{"output":[{"type":"reasoning","summary":[]},
        {"type":"message","content":[{"type":"output_text","text":"fix: b"}]}]}"#;
    assert_eq!(
        text(AiProtocol::Responses, responses).as_deref(),
        Some("fix: b")
    );
    let messages = r#"{"content":[{"type":"thinking","thinking":""},
        {"type":"text","text":"fix: "},{"type":"text","text":"c"}]}"#;
    assert_eq!(
        text(AiProtocol::Messages, messages).as_deref(),
        Some("fix: c")
    );
    let steps =
        r#"{"steps":[{"type":"model_output","content":[{"type":"text","text":"fix: d"}]}]}"#;
    assert_eq!(
        text(AiProtocol::Interactions, steps).as_deref(),
        Some("fix: d")
    );
    let outputs = r#"{"outputs":[{"type":"thought"},{"type":"text","text":"fix: e"}]}"#;
    assert_eq!(
        text(AiProtocol::Interactions, outputs).as_deref(),
        Some("fix: e")
    );
    assert_eq!(text(AiProtocol::ChatCompletions, "{}"), None);
}

#[test]
fn errors_and_thinking_are_read_from_the_reply() {
    let message = |json: &str| error_message(&Json::parse(json).unwrap());
    let nested = r#"{"type":"error","error":{"type":"not_found_error","message":"model: x"}}"#;
    assert_eq!(message(nested).as_deref(), Some("model: x"));
    assert_eq!(
        message(r#"{"message":"Unauthorized"}"#).as_deref(),
        Some("Unauthorized")
    );
    assert_eq!(message(r#"{"error":"bad"}"#), None);

    assert_eq!(
        without_thinking("<think>\nhmm\n</think>\n\nfix: a"),
        "\n\nfix: a"
    );
    assert_eq!(without_thinking("<think>unfinished"), "");
    assert_eq!(without_thinking("fix: <think>"), "fix: <think>");
}

/// 经 `curl` 向本机的临时服务端发送请求：密钥位于请求头中，正文中的引号、反斜杠、换行和汉字
/// 到达时不变，回答取自响应。没有 `curl` 时跳过。
#[test]
fn a_request_is_sent_with_curl() {
    use std::io::{BufRead, BufReader, Read, Write};

    if Command::new("curl").arg("--version").output().is_err() {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut head = Vec::new();
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap();
            }
            if line.trim().is_empty() {
                break;
            }
            head.push(line.trim().to_owned());
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let json = r#"{"content":[{"type":"text","text":"feat: 加入 \"AI\""}]}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{json}",
            json.len()
        );
        (&stream).write_all(reply.as_bytes()).unwrap();
        (head, String::from_utf8(body).unwrap())
    });

    let endpoint = Endpoint {
        protocol: AiProtocol::Messages,
        provider_name: None,
        base_url: format!("http://127.0.0.1:{port}/v1"),
        model: "m".into(),
        context_window: None,
        effort: None,
        api_key: Some("sk-secret".into()),
        timeout: 30,
        stream_idle_timeout: Some(120),
        verify_certificate: true,
        headers: BTreeMap::new(),
        thinking: None,
    };
    let mut curl = Command::new("curl");
    curl.args(["--noproxy", "*"]);
    let input = "diff \"a\\b\"\n+提交";
    let text = complete(&endpoint, "S", input, curl, &Cancel::default()).unwrap();
    assert_eq!(text, "feat: 加入 \"AI\"");

    let (head, body) = server.join().unwrap();
    assert_eq!(head[0], "POST /v1/messages HTTP/1.1");
    assert!(head.contains(&"x-api-key: sk-secret".to_owned()));
    assert!(head.contains(&"Content-Type: application/json".to_owned()));
    let sent = Json::parse(&body).unwrap();
    let content = sent.get("messages").unwrap().as_array().unwrap()[0].get("content");
    assert_eq!(content.and_then(Json::as_str), Some(input));
}

#[test]
fn model_catalog_reads_pages_with_one_service_identity() {
    use ThinkingLevel::{Default, High, Low, Max, Off, On};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    if Command::new("curl").arg("--version").output().is_err() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (target, reply) in [
            (
                "/v1/models",
                r#"{"data":[{"id":"alpha","max_input_tokens":42000,
                "capabilities":{"thinking":{"supported":true,"types":{"adaptive":{"supported":true},
                "disabled":{"supported":true}}},"effort":{"max":{"supported":true},"xhigh":{"supported":false}}}}],
                "has_more":true,"last_id":"alpha+ &=?"}"#,
            ),
            (
                "/v1/models?after_id=alpha%2b+%26%3d%3f",
                r#"{"data":[{"id":"alpha"},{"id":"beta"},{"id":"deepseek-flash",
                    "effort":{"supported_levels":["low","high","max"],"default_level":"high"}}],
                    "has_more":false}"#,
            ),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(
                line.trim().to_ascii_lowercase(),
                format!("get {target} http/1.1")
            );
            let auth = reader
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .any(|line| line.eq_ignore_ascii_case("x-api-key: k"));
            assert!(auth);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    let mut service = endpoint(AiProtocol::Messages);
    service.base_url = url;
    let mut curl = Command::new("curl");
    curl.args(["--noproxy", "*"]);
    let models = fetch_endpoint_catalog(&service, curl, &Cancel::default()).unwrap();
    server.join().unwrap();
    assert_eq!(
        models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta", "deepseek-flash"]
    );
    assert_eq!(models[0].context_window, Some(42000));
    assert_eq!(
        models[0]
            .thinking
            .as_ref()
            .unwrap()
            .levels()
            .collect::<Vec<_>>(),
        [Default, Off, On, Max]
    );
    assert!(models[1].thinking.is_none());
    assert_eq!(
        models[2]
            .thinking
            .as_ref()
            .unwrap()
            .levels()
            .collect::<Vec<_>>(),
        [Default, Off, Low, High, Max]
    );
}

/// 服务器返回错误时，结果包含状态码和说明。没有 `curl` 时跳过。
#[test]
fn an_error_reply_gives_the_status_and_message() {
    use std::io::{BufRead, BufReader, Write};

    if Command::new("curl").arg("--version").output().is_err() {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        let json = r#"{"error":{"message":"Incorrect API key"}}"#;
        let reply = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
            json.len()
        );
        (&stream).write_all(reply.as_bytes()).unwrap();
    });
    let endpoint = Endpoint {
        base_url: format!("http://127.0.0.1:{port}/v1"),
        ..endpoint(AiProtocol::ChatCompletions)
    };
    let mut curl = Command::new("curl");
    curl.args(["--noproxy", "*"]);
    let error = complete(&endpoint, "S", "U", curl, &Cancel::default()).unwrap_err();
    assert!(
        matches!(error, AiError::Status(401, Some(ref m)) if m == "Incorrect API key"),
        "{error:?}"
    );
    server.join().unwrap();
}

/// 发送前已取消时不发送请求，结果为已取消。没有 `curl` 时跳过。
#[test]
fn a_cancelled_request_is_not_sent() {
    if Command::new("curl").arg("--version").output().is_err() {
        return;
    }
    let cancel = Cancel::default();
    cancel.cancel();
    let curl = Command::new("curl");
    let error = complete(&endpoint(AiProtocol::Messages), "S", "U", curl, &cancel).unwrap_err();
    assert!(
        matches!(error, AiError::Send(SendError::Cancelled)),
        "{error:?}"
    );
}

#[test]
fn streamed_deltas_are_read_from_each_protocol() {
    let json = |text: &str| Json::parse(text).unwrap();
    assert_eq!(
        stream_delta(
            AiProtocol::ChatCompletions,
            &json(r#"{"choices":[{"delta":{"content":"你"}}]}"#)
        )
        .as_deref(),
        Some("你")
    );
    assert_eq!(
        stream_delta(
            AiProtocol::Messages,
            &json(r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"好"}}"#)
        )
        .as_deref(),
        Some("好")
    );
    assert_eq!(
        stream_delta(
            AiProtocol::Responses,
            &json(r#"{"type":"response.output_text.delta","delta":"！"}"#)
        )
        .as_deref(),
        Some("！")
    );
    // 非文本增量不产生文字。
    assert_eq!(
        stream_delta(
            AiProtocol::Messages,
            &json(r#"{"type":"message_start","message":{}}"#)
        ),
        None
    );
}

#[test]
fn thinking_is_sent_in_each_protocol() {
    use AiProtocol::{ChatCompletions, Interactions, Messages, Responses};
    use ThinkingLevel::{BetweenTools, Max, Minimal, Off, XHigh};
    use ThinkingRequest::{Adaptive, Budget, Effort, Level, Toggle};

    for (protocol, thinking, expected) in [
        (
            ChatCompletions,
            Effort(XHigh),
            r#"{"reasoning_effort":"xhigh"}"#,
        ),
        (
            ChatCompletions,
            Toggle(false),
            r#"{"enable_thinking":false}"#,
        ),
        (Responses, Effort(Off), r#"{"reasoning":{"effort":"none"}}"#),
        (
            Messages,
            Adaptive(Max),
            r#"{"thinking":{"type":"adaptive"},"output_config":{"effort":"max"}}"#,
        ),
        (
            Messages,
            Adaptive(BetweenTools),
            r#"{"thinking":{"type":"between_tools"}}"#,
        ),
        (
            Messages,
            Budget(Some(8192)),
            r#"{"thinking":{"type":"enabled","budget_tokens":8192},"max_tokens":9216}"#,
        ),
        (
            Interactions,
            Level(Minimal),
            r#"{"generation_config":{"thinking_level":"minimal"}}"#,
        ),
    ] {
        let mut service = endpoint(protocol);
        let default = request(&service, "system", "hi").1;
        service.thinking = Some(thinking);
        let single = request(&service, "system", "hi").1;
        let chat = chat_request_with(&service, &[ChatMessage::new("user", "hi")], &[], true).1;
        let expected = Json::parse(expected).unwrap();
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(single.get(key), Some(value), "{protocol:?}: {key}");
            assert_eq!(chat.get(key), Some(value), "{protocol:?}: {key}");
            assert_ne!(default.get(key), Some(value), "{protocol:?}: {key}");
        }
    }
}

/// 四种协议都带上工具定义并要求流式返回。
#[test]
fn native_tools_are_sent_in_each_protocol() {
    let tools = [ToolDef {
        name: "read_file".into(),
        description: "Read a file.".into(),
        schema: Json::parse(r#"{"type":"object"}"#).unwrap(),
    }];
    for protocol in [
        AiProtocol::ChatCompletions,
        AiProtocol::Messages,
        AiProtocol::Responses,
        AiProtocol::Interactions,
    ] {
        let (_, body) = chat_request_with(
            &endpoint(protocol),
            &[ChatMessage::new("user", "hi")],
            &tools,
            true,
        );
        let json = body.compact();
        assert!(json.contains(r#""name":"read_file""#), "{json}");
        assert!(json.contains(r#""description":"Read a file.""#), "{json}");
        assert!(json.contains(r#""stream":true"#), "{json}");
    }
}

/// 各协议回放助手的工具调用与工具结果，保证多轮对话能接着往下跑。
#[test]
fn tool_calls_and_results_are_replayed_in_each_protocol() {
    let calls = [ToolCall {
        id: "c1".into(),
        name: "read_file".into(),
        arguments: r#"{"path":"a.txt"}"#.into(),
    }];
    let messages = [
        ChatMessage::assistant_calls("读一下", calls.to_vec()),
        ChatMessage::tool_result("c1", "line 1"),
    ];
    let body = |protocol| {
        chat_request_with(&endpoint(protocol), &messages, &[], false)
            .1
            .compact()
    };
    let chat = body(AiProtocol::ChatCompletions);
    assert!(chat.contains(r#""tool_calls""#), "{chat}");
    assert!(chat.contains(r#""tool_call_id":"c1""#), "{chat}");
    let messages_body = body(AiProtocol::Messages);
    assert!(
        messages_body.contains(r#""type":"tool_use""#),
        "{messages_body}"
    );
    assert!(
        messages_body.contains(r#""type":"tool_result""#),
        "{messages_body}"
    );
    assert!(
        messages_body.contains(r#""tool_use_id":"c1""#),
        "{messages_body}"
    );
    let responses = body(AiProtocol::Responses);
    assert!(
        responses.contains(r#""type":"function_call""#),
        "{responses}"
    );
    assert!(
        responses.contains(r#""type":"function_call_output""#),
        "{responses}"
    );
    assert!(responses.contains(r#""call_id":"c1""#), "{responses}");
    let interactions = body(AiProtocol::Interactions);
    assert!(
        interactions.contains(r#""type":"function_result""#)
            && interactions.contains(r#""call_id":"c1""#),
        "{interactions}"
    );
}

#[test]
fn byte_fragmented_streams_preserve_unicode_errors_usage_and_response_items() {
    let mut stream = ReplyStream::default();
    let events = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"中文🦀\"}\r\ndata: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"r\",\"type\":\"reasoning\",\"encrypted_content\":\"opaque\"}}\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"total_tokens\":123}}}\n";
    let visible = std::sync::Mutex::new(String::new());
    for byte in events.bytes() {
        stream.feed(AiProtocol::Responses, &[byte], &|s| {
            visible.lock().unwrap().push_str(s)
        });
    }
    assert_eq!(visible.into_inner().unwrap(), "中文🦀");
    assert_eq!(stream.tokens, Some(123));
    let mut answer = ChatMessage::new("assistant", "hello");
    answer.response_items = std::mem::take(&mut stream.items);
    assert_eq!(
        responses_item(&answer)[0]
            .get("encrypted_content")
            .and_then(Json::as_str),
        Some("opaque")
    );
    stream.feed(AiProtocol::Responses,b"data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"provider failed\"}}}\n",&|_|{});
    assert_eq!(stream.error.as_deref(), Some("provider failed"));
}

#[test]
fn named_provider_credentials_and_headers_do_not_cross_service_boundaries() {
    let (config, _) = winc_config::Config::parse(
        r#"{"ai":{"apiKey":"global-key","headers":{"X-Global":"global"},"provider":"local","providers":[{"name":"local","model":"test","baseUrl":"http://localhost","headers":{"X-Local":"yes"}}]}}"#,
    );
    let endpoint = Endpoint::from_config(&config).unwrap();
    assert!(endpoint.api_key.is_none());
    assert!(!endpoint.headers.contains_key("X-Global"));
    assert_eq!(
        endpoint.headers.get("X-Local").map(String::as_str),
        Some("yes")
    );
}

#[test]
fn image_attachments_and_hosted_search_use_the_provider_contract() {
    let mut message = ChatMessage::new("user", "这张图");
    let uri = image_data(b"\x89PNG\r\n\x1a\nfixture").unwrap();
    assert!(image_data(b"not an image").is_none());
    message.images.push(uri.clone());
    for (protocol, kind) in [
        (AiProtocol::Messages, "image"),
        (AiProtocol::Responses, "input_image"),
        (AiProtocol::ChatCompletions, "image_url"),
        (AiProtocol::Interactions, "image"),
    ] {
        let (_, body) = chat_request_with(
            &endpoint(protocol),
            std::slice::from_ref(&message),
            &[],
            true,
        );
        let turns = body
            .get("messages")
            .or_else(|| body.get("input"))
            .unwrap()
            .as_array()
            .unwrap();
        let parts = turns[0].get("content").unwrap().as_array().unwrap();
        assert_eq!(parts[0].get("text").unwrap().as_str(), Some("这张图"));
        let image = &parts[1];
        assert_eq!(image.get("type").unwrap().as_str(), Some(kind));
        match protocol {
            AiProtocol::Responses => {
                assert_eq!(image.get("image_url").unwrap().as_str(), Some(&*uri))
            }
            AiProtocol::ChatCompletions => assert_eq!(
                image.get("image_url").unwrap().get("url").unwrap().as_str(),
                Some(&*uri)
            ),
            _ => {
                let media = image.get("source").unwrap_or(image);
                assert_eq!(
                    media
                        .get("media_type")
                        .or_else(|| media.get("mime_type"))
                        .unwrap()
                        .as_str(),
                    Some("image/png")
                );
                assert_eq!(
                    media.get("data").unwrap().as_str(),
                    uri.split_once(',').map(|(_, v)| v)
                );
            }
        }
    }
    let tools = [ToolDef {
        name: "web_search".into(),
        description: "search".into(),
        schema: Json::Null,
    }];
    let (_, body) = chat_request_with(&endpoint(AiProtocol::Responses), &[message], &tools, true);
    assert!(body.compact().contains("web_search_call.action.sources"));
    assert_eq!(
        body.get("tools").unwrap().as_array().unwrap()[0].compact(),
        r#"{"type":"web_search"}"#
    );
    let item=Json::parse(r#"{"content":[{"annotations":[{"title":"Docs","url":"https://docs.example"}]}],"action":{"sources":[{"url":"https://docs.example"},{"url":"file:///local"}]}}"#).unwrap();
    assert_eq!(
        web_sources(&item),
        vec![("Docs".into(), "https://docs.example".into())]
    );
}

#[test]
fn gemini_stream_replays_signed_steps_and_complete_function_arguments() {
    let frames = [
        r#"{"event_type":"step.start","index":0,"step":{"type":"thought"}}"#,
        r#"{"event_type":"step.delta","index":0,"delta":{"type":"thought_signature","signature":"opaque"}}"#,
        r#"{"event_type":"step.start","index":1,"step":{"type":"model_output"}}"#,
        r#"{"event_type":"step.delta","index":1,"delta":{"type":"text","text":"读取"}}"#,
        r#"{"event_type":"step.start","index":2,"step":{"type":"function_call","arguments":{},"name":"read_file","id":"c1"}}"#,
        r#"{"event_type":"step.delta","index":2,"delta":{"type":"arguments_delta","arguments":"{\"path\":"}}"#,
        r#"{"event_type":"step.delta","index":2,"delta":{"type":"arguments_delta","arguments":"\"a\"}"}}"#,
        r#"{"event_type":"interaction.completed","interaction":{"status":"requires_action","usage":{"total_tokens":41}}}"#,
    ];
    let mut stream = ReplyStream::default();
    let visible = std::sync::Mutex::new(String::new());
    for f in frames {
        for b in format!("data: {f}\n").bytes() {
            stream.feed(AiProtocol::Interactions, &[b], &|t| {
                visible.lock().unwrap().push_str(t)
            });
        }
    }
    let reply = stream.interactions.reply(stream.tokens).unwrap();
    assert_eq!(visible.into_inner().unwrap(), "读取");
    assert_eq!(reply.tokens, Some(41));
    assert_eq!(reply.calls[0].arguments, r#"{"path":"a"}"#);
    let mut m = ChatMessage::assistant_calls(reply.text, reply.calls);
    m.replay_protocol = AiProtocol::Interactions;
    m.response_items = reply.response_items;
    assert!(
        !responses_item(&m)
            .iter()
            .any(|item| item.compact().contains("opaque"))
    );
    let (_, body) = chat_request_with(
        &endpoint(AiProtocol::Interactions),
        &[m, ChatMessage::tool_result("c1", "内容")],
        &[],
        true,
    );
    let steps = body.get("input").unwrap().as_array().unwrap();
    assert_eq!(steps[0].get("signature").unwrap().as_str(), Some("opaque"));
    assert_eq!(steps[3].get("call_id").unwrap().as_str(), Some("c1"));
    assert_eq!(steps[3].get("name").unwrap().as_str(), Some("read_file"));
}

#[test]
fn claude_replays_its_signed_blocks_and_keeps_them_out_of_visible_text() {
    let mut stream = ReplyStream::default();
    for event in [
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"internal"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed"}}"#,
        r#"{"type":"content_block_start","index":1,"content_block":{"id":"c","type":"tool_use","name":"read_file","input":{}}}"#,
        r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a\"}"}}"#,
    ] {
        stream.feed(
            AiProtocol::Messages,
            format!("data: {event}\n").as_bytes(),
            &|_| panic!("Unexpected display text"),
        );
    }
    let mut m = ChatMessage::assistant_calls("", stream.calls.finish());
    m.replay_protocol = AiProtocol::Messages;
    m.response_items = stream.blocks.finish().unwrap();
    let body = anthropic_message(&m);
    let blocks = body.get("content").unwrap().as_array().unwrap();
    assert_eq!(blocks[0].get("signature").unwrap().as_str(), Some("signed"));
    assert_eq!(
        blocks[1]
            .get("input")
            .unwrap()
            .get("path")
            .unwrap()
            .as_str(),
        Some("a")
    );
    assert!(
        !openai_message(&endpoint(AiProtocol::ChatCompletions), &m)
            .compact()
            .contains("internal")
    );
}

#[test]
fn streaming_progress_counts_reasoning_and_tools_but_not_sse_keepalives() {
    let mut stream = ReplyStream::default();
    let feed = |stream: &mut ReplyStream, protocol, input: &str| {
        stream.feed(protocol, input.as_bytes(), &|_| {
            panic!("Unexpected visible text")
        })
    };
    let protocol = AiProtocol::ChatCompletions;
    for input in [
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n",
        ": keep-alive\n\n",
        "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        "data: {}\n\ndata: [invalid]\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":",
    ] {
        assert!(!feed(&mut stream, protocol, input));
    }
    assert!(feed(&mut stream, protocol, "\"working\"}}]}\n\n"));
    assert!(feed(
        &mut stream,
        protocol,
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\"}}]}}]}\n\n"
    ));
    assert!(feed(
        &mut stream,
        AiProtocol::Messages,
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"working\"}}\n"
    ));
    assert!(feed(
        &mut stream,
        AiProtocol::Responses,
        "data: {\"type\":\"response.function_call_arguments.delta\",\"delta\":\"{}\"}\n"
    ));
    assert!(feed(
        &mut stream,
        AiProtocol::Interactions,
        "data: {\"event_type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"arguments_delta\",\"arguments\":\"{}\"}}\n"
    ));
}

#[cfg(unix)]
#[test]
fn a_stream_can_outlast_the_request_timeout_while_tool_arguments_are_arriving() {
    let mut service = endpoint(AiProtocol::ChatCompletions);
    service.timeout = 1;
    service.stream_idle_timeout = Some(1);
    let mut curl = Command::new("sh");
    // Exercise both clocks: curl must be allowed to outlive a one-second
    // request, and the process watchdog must notice events without visible text.
    curl.args(["-c", r#"
        case " $* " in *" --max-time 1 "*) exit 28 ;; esac
        printf 'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n'
        printf '%s\n\n' 'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"read","function":{"name":"read_file","arguments":"{"}}]}}]}'
        for fragment in 1 2 3 4 5; do
            sleep 0.3
            printf '%s\n\n' 'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":" "}}]}}]}'
        done
        printf '%s\n\n' 'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]},"finish_reason":"tool_calls"}]}' 'data: [DONE]'
    "#, "model"]);
    let reply = stream_tools(
        &service,
        &[],
        &[],
        curl,
        &Cancel::default(),
        std::sync::Arc::new(|_| panic!("Tool arguments must not appear as chat text")),
        None,
    )
    .unwrap();
    assert_eq!(reply.calls.len(), 1);
    assert_eq!(reply.calls[0].arguments, "{     }");
}

#[cfg(unix)]
#[test]
fn a_stalled_stream_times_out_and_a_user_cancel_keeps_its_own_status() {
    use std::sync::Arc;
    for stop in [true, false] {
        let mut service = endpoint(AiProtocol::ChatCompletions);
        service.stream_idle_timeout = Some(1);
        let mut curl = Command::new("sh");
        curl.args([
            "-c",
            r#"
            printf 'HTTP/1.1 200 OK\r\n\r\ndata: {"choices":[{"delta":{"content":"partial"}}]}\n\n'
            sleep 5
        "#,
            "model",
        ]);
        let cancel = Cancel::default();
        let handle = cancel.clone();
        let result = stream_tools(
            &service,
            &[],
            &[],
            curl,
            &cancel,
            Arc::new(move |_| {
                if stop {
                    handle.cancel();
                }
            }),
            None,
        );
        if stop {
            assert!(matches!(result, Err(AiError::Send(SendError::Cancelled))));
        } else {
            assert!(matches!(result, Err(AiError::Send(SendError::Timeout))));
            assert!(!cancel.is_cancelled());
        }
    }
}

#[test]
fn private_tool_replay_is_scoped_to_a_provider_address_and_model() {
    let mut ep = endpoint(AiProtocol::ChatCompletions);
    ep.provider_name = Some("team".into());
    ep.model = "workbuddy/deepseek-v4.1-flash".into();
    ep.thinking = Some(ThinkingRequest::Effort(ThinkingLevel::Max));
    let mut m = ChatMessage::assistant_calls(
        "",
        vec![ToolCall {
            id: "a".into(),
            name: "list_files".into(),
            arguments: "{}".into(),
        }],
    );
    m.replay_protocol = ep.protocol;
    m.response_items.push(replay::encode(&ep, "private-marker"));
    assert!(!format!("{m:?}").contains("private-marker"));
    assert!(!m.response_items[0].contains("example.com"));
    let body = |ep: &Endpoint| chat_request_with(ep, std::slice::from_ref(&m), &[], true).1;
    let encoded = body(&ep);
    assert!(
        encoded
            .compact()
            .contains(r#""reasoning_content":"private-marker""#)
    );
    assert_eq!(
        encoded.get("reasoning_effort").unwrap().as_str(),
        Some("max")
    );
    assert_eq!(
        encoded
            .get("thinking")
            .unwrap()
            .get("type")
            .unwrap()
            .as_str(),
        Some("enabled")
    );
    for other in [
        Endpoint {
            provider_name: Some("different".into()),
            ..ep.clone()
        },
        Endpoint {
            base_url: "https://other.example".into(),
            ..ep.clone()
        },
        Endpoint {
            model: "other".into(),
            ..ep.clone()
        },
        Endpoint {
            protocol: AiProtocol::Responses,
            ..ep.clone()
        },
        Endpoint {
            protocol: AiProtocol::Messages,
            ..ep.clone()
        },
        Endpoint {
            protocol: AiProtocol::Interactions,
            ..ep.clone()
        },
    ] {
        assert!(!body(&other).compact().contains("private-marker"));
    }
    ep.thinking = Some(ThinkingRequest::Effort(ThinkingLevel::Off));
    assert!(body(&ep).get("reasoning_effort").is_none());
    assert_eq!(
        body(&ep)
            .get("thinking")
            .unwrap()
            .get("type")
            .unwrap()
            .as_str(),
        Some("disabled")
    );
    ep.model = "unknown".into();
    assert!(body(&ep).get("thinking").is_none());
}
