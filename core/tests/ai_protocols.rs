//! Exercise the public client against loopback only. Waiting for the first
//! delta before sending the last one proves our HTTP layer does not buffer SSE.
use paperloom_core::translate::client::Config;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{Duration, Instant},
};

fn accept(listener: &TcpListener) -> TcpStream {
    let until = Instant::now() + Duration::from_secs(5);
    listener.set_nonblocking(true).unwrap();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                return stream;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => panic!("local service did not get a request: {e}"),
        }
    }
}

fn read_request(socket: &TcpStream) -> (String, Value) {
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    let mut size = 0usize;
    for line in reader.by_ref().lines() {
        let line = line.unwrap().to_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("content-length:") {
            size = n.trim().parse().unwrap();
        }
        headers.push_str(&line);
        headers.push('\n');
    }
    let mut body = vec![0; size];
    reader.read_exact(&mut body).unwrap();
    (
        headers,
        if size == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

fn respond(socket: &mut TcpStream, status: &str, body: &str) {
    write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

#[tokio::test]
async fn versioned_discovery_and_non_streaming_gateway_fallback() -> Result<(), String> {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        let mut socket = accept(&server);
        assert!(read_request(&socket).0.starts_with("get /models "));
        respond(&mut socket, "404 Not Found", "{}");
        let mut socket = accept(&server);
        assert!(read_request(&socket).0.starts_with("get /v1/models "));
        respond(&mut socket, "200 OK", r#"{"data":[{"id":"compatible"}]}"#);
        let mut socket = accept(&server);
        let (header, body) = read_request(&socket);
        assert!(header.starts_with("post /v1/responses "));
        assert_eq!(body["stream"], true);
        assert!(body["temperature"].is_number());
        respond(
            &mut socket,
            "400 Bad Request",
            r#"{"error":{"message":"Unsupported temperature"}}"#,
        );
        let mut socket = accept(&server);
        let (_, body) = read_request(&socket);
        assert_eq!(body["stream"], true);
        assert!(body.get("temperature").is_none());
        respond(&mut socket, "200 OK", r#"{"output_text":"成功"}"#);
    });
    let mut cfg = Config {
        format: "responses".into(),
        base_url: format!("http://{addr}"),
        model: "compatible".into(),
        api_key: "fixture".into(),
        disable_temp: false,
    };
    let (models, suggestion) = cfg.discover_models().await?;
    assert_eq!(models, ["compatible"]);
    assert_eq!(cfg.base_url, format!("http://{addr}"));
    cfg.base_url = suggestion.unwrap();
    assert_eq!(cfg.base_url, format!("http://{addr}/v1"));
    let mut output = String::new();
    let result = cfg
        .stream("instructions", "test", |part| output.push_str(part))
        .await?;
    thread.join().unwrap();
    assert_eq!(output, "成功");
    assert_eq!(result, output);
    Ok(())
}

#[test]
fn model_lists_and_multimodal_requests_really_stream() -> Result<(), String> {
    // GPUI polls network tasks without an ambient Tokio runtime.
    futures_lite::future::block_on(check_streaming_protocols())
}

async fn check_streaming_protocols() -> Result<(), String> {
    for (protocol, endpoint, first, second, end) in [
        (
            "openai",
            "chat/completions",
            json!({"choices":[{"delta":{"content":"第"}}]}),
            json!({"choices":[{"delta":{"content":"二"}}]}),
            "[DONE]",
        ),
        (
            "responses",
            "responses",
            json!({"type":"response.output_text.delta","delta":"第"}),
            json!({"type":"response.output_text.delta","delta":"二"}),
            r#"{"type":"response.completed","response":{"error":null,"output_text":"第二"}}"#,
        ),
        (
            "anthropic",
            "messages",
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"第"}}),
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"二"}}),
            r#"{"type":"message_stop"}"#,
        ),
    ] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut models = accept(&server);
            let (headers, _) = read_request(&models);
            assert!(headers.starts_with("get /proxy/v1/models "));
            let list = json!({"data":[{"id":"vendor/model"},{"id":"vendor/model"}]}).to_string();
            write!(models, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}", list.len()).unwrap();
            drop(models);
            let mut stream = accept(&server);
            let (headers, request) = read_request(&stream);
            assert!(headers.starts_with(&format!("post /proxy/v1/{endpoint} ")));
            assert_eq!(request["model"], "vendor/model");
            assert_eq!(request["stream"], true);
            assert!(request.get("temperature").is_none());
            if protocol == "anthropic" {
                assert!(
                    headers.contains("x-api-key: fixture")
                        && headers.contains("anthropic-version: 2023-06-01")
                );
                assert_eq!(
                    request["messages"][0]["content"][0]["source"]["data"],
                    "abc"
                );
            } else {
                assert!(headers.contains("authorization: bearer fixture"));
                if protocol == "responses" {
                    assert_eq!(
                        request["input"][0]["content"][1]["image_url"],
                        "data:image/jpeg;base64,abc"
                    );
                    assert_eq!(request["store"], false);
                } else {
                    assert_eq!(
                        request["messages"][1]["content"][1]["image_url"]["url"],
                        "data:image/jpeg;base64,abc"
                    );
                }
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: ping\r\n\r\ndata: {first}\r\n\r\n").unwrap();
            stream.flush().unwrap();
            assert_eq!(rx.recv_timeout(Duration::from_secs(4)).unwrap(), "第");
            write!(stream, "data: {second}\n\ndata: {end}\n\n").unwrap();
        });
        let cfg = Config {
            format: protocol.into(),
            base_url: format!("http://{addr}/proxy/v1/{endpoint}/"),
            model: "vendor/model".into(),
            api_key: "fixture".into(),
            disable_temp: true,
        };
        assert_eq!(cfg.models().await?, ["vendor/model"]);
        let result = cfg
            .stream_media("instructions", "question", Some("abc"), |token| {
                let _ = tx.send(token.to_owned());
            })
            .await;
        thread.join().unwrap();
        assert_eq!(result?, "第二");
    }
    Ok(())
}
