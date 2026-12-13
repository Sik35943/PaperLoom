//! Lightweight HTTP/HTTPS client.
//! - Windows: uses OS-native WinHTTP (`winhttp.dll`, 0 bytes in binary) with
//!   HTTP/2, Schannel TLS 1.3, automatic system proxy, and transparent gzip/deflate.
//! - macOS/other: uses `reqwest` with native TLS.
use std::time::Duration;

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

#[cfg(windows)]
mod imp {
    use super::Response;
    use std::ffi::c_void;
    use std::sync::LazyLock;
    use std::time::Duration;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    struct Handle(*mut c_void);
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    static SESSION: LazyLock<Result<Handle, String>> = LazyLock::new(|| unsafe {
        let mut h = WinHttpOpen(
            w!("PaperLoom/1.1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h.is_null() {
            h = WinHttpOpen(
                w!("PaperLoom/1.1"),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if h.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let decomp: u32 = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        let _ = WinHttpSetOption(
            Some(h),
            WINHTTP_OPTION_DECOMPRESSION,
            Some(&decomp.to_ne_bytes()),
        );
        let h2: u32 = WINHTTP_PROTOCOL_FLAG_HTTP2;
        let _ = WinHttpSetOption(
            Some(h),
            WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
            Some(&h2.to_ne_bytes()),
        );
        Ok(Handle(h))
    });

    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct ParsedUrl<'a> {
        https: bool,
        host: &'a str,
        port: u16,
        path_and_query: &'a str,
    }

    fn parse_url(url: &str) -> Result<ParsedUrl<'_>, String> {
        let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(format!("不支持的协议地址: {url}"));
        };
        let (authority, path_and_query) = match rest.find(['/', '?']) {
            Some(i) => {
                if rest.as_bytes()[i] == b'?' {
                    (&rest[..i], &rest[i..])
                } else {
                    (&rest[..i], &rest[i..])
                }
            }
            None => (rest, "/"),
        };
        let default_port = if https { 443 } else { 80 };
        let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
            let Some(end) = inner.find(']') else {
                return Err("无效的 IPv6 地址".into());
            };
            let host = &inner[..end];
            let port = inner[end + 1..]
                .strip_prefix(':')
                .map(|p| p.parse::<u16>().map_err(|_| "无效端口号".to_owned()))
                .transpose()?
                .unwrap_or(default_port);
            (host, port)
        } else if let Some((h, p)) = authority.rsplit_once(':') {
            (h, p.parse::<u16>().map_err(|_| format!("无效端口号: {p}"))?)
        } else {
            (authority, default_port)
        };
        if host.is_empty() {
            return Err("请求地址缺少主机名".into());
        }
        Ok(ParsedUrl {
            https,
            host,
            port,
            path_and_query,
        })
    }

    fn open_and_send(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<(Handle, Handle, u16), String> {
        let parsed = parse_url(url)?;
        let session = SESSION.as_ref().map_err(Clone::clone)?;
        let host_w = wide_z(parsed.host);
        let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), parsed.port, 0) };
        if connect.is_null() {
            return Err("WinHTTP 连接失败".into());
        }
        let connect = Handle(connect);

        let verb_w = wide_z(method);
        let obj = if parsed.path_and_query.starts_with('?') {
            format!("/{}", parsed.path_and_query)
        } else {
            parsed.path_and_query.to_owned()
        };
        let obj_w = wide_z(&obj);
        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req = unsafe {
            WinHttpOpenRequest(
                connect.0,
                PCWSTR(verb_w.as_ptr()),
                PCWSTR(obj_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        };
        if req.is_null() {
            return Err("WinHTTP 打开请求失败".into());
        }
        let req = Handle(req);

        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        unsafe {
            let _ = WinHttpSetTimeouts(req.0, 10_000.min(ms), 10_000.min(ms), ms, ms);
        }

        if !headers.is_empty() {
            let mut joined = String::new();
            for (k, v) in headers {
                joined.push_str(k);
                joined.push_str(": ");
                joined.push_str(v);
                joined.push_str("\r\n");
            }
            let h_w: Vec<u16> = joined.encode_utf16().collect();
            unsafe {
                WinHttpAddRequestHeaders(
                    req.0,
                    &h_w,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
                .map_err(|e| format!("设置请求头失败: {e}"))?;
            }
        }

        let (ptr, len) = match body {
            Some(b) if !b.is_empty() => (Some(b.as_ptr() as *const c_void), b.len() as u32),
            _ => (None, 0),
        };
        unsafe {
            WinHttpSendRequest(req.0, None, ptr, len, len, 0)
                .map_err(|e| format!("网络请求失败: {e}"))?;
            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|e| format!("接收响应失败: {e}"))?;
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let mut idx: u32 = 0;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut status_len,
                &mut idx,
            )
            .map_err(|e| format!("读取状态码失败: {e}"))?;
        }

        Ok((connect, req, status as u16))
    }

    pub async fn request(
        method: &'static str,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<Response, String> {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = (|| {
                let (_conn, req, status) =
                    open_and_send(method, &url, &headers, body.as_deref(), timeout)?;
                let mut out = Vec::new();
                let mut buf = [0u8; 16 * 1024];
                loop {
                    let mut read = 0u32;
                    unsafe {
                        WinHttpReadData(
                            req.0,
                            buf.as_mut_ptr() as *mut c_void,
                            buf.len() as u32,
                            &mut read,
                        )
                        .map_err(|e| format!("读取响应体失败: {e}"))?;
                    }
                    if read == 0 {
                        break;
                    }
                    out.extend_from_slice(&buf[..read as usize]);
                }
                Ok(Response { status, body: out })
            })();
            let _ = tx.send_blocking(res);
        });
        rx.recv().await.map_err(|_| "HTTP 任务已中止".to_owned())?
    }

    pub async fn stream_post(
        url: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        timeout: Duration,
        mut on_chunk: impl FnMut(&[u8]) -> Result<bool, String>,
    ) -> Result<(u16, String), String> {
        let (tx, rx) = async_channel::bounded::<Result<Vec<u8>, String>>(32);
        let (st_tx, st_rx) = async_channel::bounded::<Result<(u16, Option<String>), String>>(1);

        std::thread::spawn(move || {
            let (_conn, req, status) =
                match open_and_send("POST", &url, &headers, Some(&body), timeout) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = st_tx.send_blocking(Err(e));
                        return;
                    }
                };
            if status >= 400 {
                let mut err_buf = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let mut read = 0u32;
                    let ok = unsafe {
                        WinHttpReadData(
                            req.0,
                            buf.as_mut_ptr() as *mut c_void,
                            buf.len() as u32,
                            &mut read,
                        )
                    };
                    if ok.is_err() || read == 0 {
                        break;
                    }
                    err_buf.extend_from_slice(&buf[..read as usize]);
                    if err_buf.len() >= 16384 {
                        break;
                    }
                }
                let _ = st_tx.send_blocking(Ok((
                    status,
                    Some(String::from_utf8_lossy(&err_buf).into_owned()),
                )));
                return;
            }
            if st_tx.send_blocking(Ok((status, None))).is_err() {
                return;
            }
            let mut buf = [0u8; 4096];
            loop {
                // Reading a fixed 4 KiB can block until EOF for short SSE answers.
                // Request only the bytes WinHTTP already has for this event.
                if tx.is_closed() {
                    break;
                }
                let mut available = 0u32;
                if let Err(e) = unsafe { WinHttpQueryDataAvailable(req.0, &mut available) } {
                    let _ = tx.send_blocking(Err(format!("流式读取失败: {e}")));
                    break;
                }
                if available == 0 {
                    break;
                }
                let mut read = 0u32;
                let res = unsafe {
                    WinHttpReadData(
                        req.0,
                        buf.as_mut_ptr() as *mut c_void,
                        available.min(buf.len() as u32),
                        &mut read,
                    )
                };
                match res {
                    Ok(()) if read == 0 => break,
                    Ok(()) => {
                        if tx.send_blocking(Ok(buf[..read as usize].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send_blocking(Err(format!("流式读取失败: {e}")));
                        break;
                    }
                }
            }
        });

        let (status, err_body) = st_rx
            .recv()
            .await
            .map_err(|_| "HTTP 任务已中止".to_owned())??;
        if let Some(body) = err_body {
            return Ok((status, body));
        }
        while let Ok(chunk) = rx.recv().await {
            let data = chunk?;
            if on_chunk(&data)? {
                break;
            }
        }
        Ok((status, String::new()))
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Response;
    use futures_util::StreamExt;
    use reqwest::Client;
    use std::future::{poll_fn, Future};
    use std::sync::LazyLock;
    use std::time::Duration;
    use tokio::runtime::{Builder, Runtime};

    struct Http {
        runtime: Runtime,
        client: Client,
    }

    static HTTP: LazyLock<Result<Http, String>> = LazyLock::new(|| {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("paperloom-http")
            .enable_all()
            .build()
            .map_err(|e| format!("无法初始化网络服务：{e}"))?;
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(100))
            .user_agent("PaperLoom/1.1")
            .build()
            .map_err(|e| format!("无法初始化 HTTPS：{e}"))?;
        Ok(Http { runtime, client })
    });

    // GPUI may poll successive chunks on different threads. Enter Tokio only
    // for each poll so that neither an enter guard nor a UI callback moves to
    // the I/O worker. Dropping the GPUI task still cancels the request.
    async fn with_http<T, F>(make: impl FnOnce(&'static Client) -> F) -> Result<T, String>
    where
        F: Future<Output = Result<T, String>>,
    {
        let http = HTTP.as_ref().map_err(Clone::clone)?;
        let mut future = std::pin::pin!(make(&http.client));
        poll_fn(|cx| {
            let _guard = http.runtime.enter();
            future.as_mut().poll(cx)
        })
        .await
    }

    pub async fn request(
        method: &'static str,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<Response, String> {
        with_http(|client| async move {
            let mut req = match method {
                "POST" => client.post(&url),
                _ => client.get(&url),
            }
            .timeout(timeout);
            for (k, v) in headers {
                req = req.header(k, v);
            }
            if let Some(b) = body {
                req = req.body(b);
            }
            let resp = req.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let body = resp.bytes().await.map_err(|e| e.to_string())?.to_vec();
            Ok(Response { status, body })
        })
        .await
    }

    pub async fn stream_post(
        url: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        timeout: Duration,
        mut on_chunk: impl FnMut(&[u8]) -> Result<bool, String>,
    ) -> Result<(u16, String), String> {
        with_http(|client| async move {
            let mut req = client.post(&url).timeout(timeout).body(body);
            for (k, v) in headers {
                req = req.header(k, v);
            }
            let resp = req.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            if status >= 400 {
                let text = resp.text().await.unwrap_or_default();
                return Ok((status, text));
            }
            let mut stream = resp.bytes_stream();
            while let Some(item) = stream.next().await {
                let chunk = item.map_err(|e| e.to_string())?;
                if on_chunk(&chunk)? {
                    break;
                }
            }
            Ok((status, String::new()))
        })
        .await
    }
}

pub use imp::{request, stream_post};

pub async fn get(
    url: String,
    headers: Vec<(String, String)>,
    timeout: Duration,
) -> Result<Response, String> {
    request("GET", url, headers, None, timeout).await
}

pub async fn post(
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    timeout: Duration,
) -> Result<Response, String> {
    request("POST", url, headers, Some(body), timeout).await
}
