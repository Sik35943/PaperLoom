use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio_util_cancel::CancelToken;

mod tokio_util_cancel {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[derive(Clone, Default)]
    pub struct CancelToken(Arc<AtomicBool>);

    impl CancelToken {
        pub fn new() -> Self {
            Self(Arc::new(AtomicBool::new(false)))
        }
        pub fn cancel(&self) {
            self.0.store(true, Ordering::SeqCst);
        }
        pub fn is_cancelled(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyHttpRequest {
    pub url: String,
    pub method: String,
    pub headers: HashMap<String, String>,
    pub body: Option<String>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyHttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamChunkEvent {
    pub request_id: String,
    pub chunk: String,
    pub done: bool,
    pub status: Option<u16>,
    pub error: Option<String>,
}

pub struct HttpProxyState {
    client: reqwest::Client,
    active_streams: Arc<Mutex<HashMap<String, CancelToken>>>,
}

impl HttpProxyState {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .build()
            .expect("failed to build reqwest client");
        Self {
            client,
            active_streams: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn build_headers(raw: &HashMap<String, String>) -> Result<HeaderMap, String> {
        let mut map = HeaderMap::new();
        for (k, v) in raw {
            let name = HeaderName::from_str(k)
                .map_err(|e| format!("invalid header name '{k}': {e}"))?;
            let val = HeaderValue::from_str(v)
                .map_err(|e| format!("invalid header value for '{k}': {e}"))?;
            map.insert(name, val);
        }
        Ok(map)
    }

    pub async fn send_request(&self, req: ProxyHttpRequest) -> Result<ProxyHttpResponse, String> {
        let method = reqwest::Method::from_str(&req.method.to_uppercase())
            .map_err(|e| format!("invalid HTTP method: {e}"))?;
        let headers = Self::build_headers(&req.headers)?;
        let mut builder = self
            .client
            .request(method, &req.url)
            .headers(headers)
            .timeout(Duration::from_secs(req.timeout_secs.unwrap_or(120)));

        if let Some(body) = req.body {
            builder = builder.body(body);
        }

        let resp = builder
            .send()
            .await
            .map_err(|e| format!("HTTP request failed: {e}"))?;

        let status = resp.status().as_u16();
        let mut resp_headers = HashMap::new();
        for (k, v) in resp.headers() {
            if let Ok(s) = v.to_str() {
                resp_headers.insert(k.to_string(), s.to_string());
            }
        }
        let body = resp
            .text()
            .await
            .map_err(|e| format!("failed reading HTTP body: {e}"))?;

        Ok(ProxyHttpResponse {
            status,
            headers: resp_headers,
            body,
        })
    }

    pub fn cancel_stream(&self, request_id: &str) {
        if let Ok(guard) = self.active_streams.lock() {
            if let Some(tok) = guard.get(request_id) {
                tok.cancel();
            }
        }
    }

    pub async fn start_stream(
        &self,
        app: AppHandle,
        request_id: String,
        req: ProxyHttpRequest,
    ) -> Result<(), String> {
        let method = reqwest::Method::from_str(&req.method.to_uppercase())
            .map_err(|e| format!("invalid HTTP method: {e}"))?;
        let headers = Self::build_headers(&req.headers)?;
        let token = CancelToken::new();
        {
            let mut guard = self.active_streams.lock().map_err(|e| e.to_string())?;
            guard.insert(request_id.clone(), token.clone());
        }

        let client = self.client.clone();
        let active_streams = self.active_streams.clone();

        tauri::async_runtime::spawn(async move {
            let mut builder = client
                .request(method, &req.url)
                .headers(headers)
                .timeout(Duration::from_secs(req.timeout_secs.unwrap_or(300)));
            if let Some(body) = req.body {
                builder = builder.body(body);
            }

            match builder.send().await {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    if status >= 400 {
                        let err_body = resp.text().await.unwrap_or_default();
                        let _ = app.emit(
                            "http-stream-chunk",
                            StreamChunkEvent {
                                request_id: request_id.clone(),
                                chunk: String::new(),
                                done: true,
                                status: Some(status),
                                error: Some(format!("HTTP {status}: {err_body}")),
                            },
                        );
                    } else {
                        let mut stream = resp.bytes_stream();
                        let mut pending_bytes: Vec<u8> = Vec::new();
                        while let Some(item) = stream.next().await {
                            if token.is_cancelled() {
                                break;
                            }
                            match item {
                                Ok(bytes) => {
                                    pending_bytes.extend_from_slice(&bytes);
                                    // Safely emit complete UTF-8 prefix so multibyte Chinese chars never split
                                    let valid_len = match std::str::from_utf8(&pending_bytes) {
                                        Ok(_) => pending_bytes.len(),
                                        Err(e) => e.valid_up_to(),
                                    };
                                    if valid_len > 0 {
                                        let text =
                                            String::from_utf8_lossy(&pending_bytes[..valid_len])
                                                .to_string();
                                        pending_bytes.drain(..valid_len);
                                        let _ = app.emit(
                                            "http-stream-chunk",
                                            StreamChunkEvent {
                                                request_id: request_id.clone(),
                                                chunk: text,
                                                done: false,
                                                status: Some(status),
                                                error: None,
                                            },
                                        );
                                    }
                                }
                                Err(e) => {
                                    let _ = app.emit(
                                        "http-stream-chunk",
                                        StreamChunkEvent {
                                            request_id: request_id.clone(),
                                            chunk: String::new(),
                                            done: true,
                                            status: Some(status),
                                            error: Some(format!("stream read error: {e}")),
                                        },
                                    );
                                    if let Ok(mut guard) = active_streams.lock() {
                                        guard.remove(&request_id);
                                    }
                                    return;
                                }
                            }
                        }
                        if !pending_bytes.is_empty() && !token.is_cancelled() {
                            let tail = String::from_utf8_lossy(&pending_bytes).to_string();
                            let _ = app.emit(
                                "http-stream-chunk",
                                StreamChunkEvent {
                                    request_id: request_id.clone(),
                                    chunk: tail,
                                    done: false,
                                    status: Some(status),
                                    error: None,
                                },
                            );
                        }
                        let _ = app.emit(
                            "http-stream-chunk",
                            StreamChunkEvent {
                                request_id: request_id.clone(),
                                chunk: String::new(),
                                done: true,
                                status: Some(status),
                                error: None,
                            },
                        );
                    }
                }
                Err(e) => {
                    let _ = app.emit(
                        "http-stream-chunk",
                        StreamChunkEvent {
                            request_id: request_id.clone(),
                            chunk: String::new(),
                            done: true,
                            status: None,
                            error: Some(format!("HTTP request failed: {e}")),
                        },
                    );
                }
            }

            if let Ok(mut guard) = active_streams.lock() {
                guard.remove(&request_id);
            }
        });

        Ok(())
    }
}
