use reqwest::{Client, Url};
use serde_json::Value;
use std::time::Duration;

pub(crate) fn kind(value: &str) -> bool {
    matches!(value, "http" | "serviceApi")
}

pub(crate) fn base(kind: &str, path: &str) -> Result<Url, String> {
    let url = Url::parse(path).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || (kind == "serviceApi" && url.fragment().is_some())
    {
        return Err(
            "Enter an HTTP(S) URL without credentials (Service API bases also exclude fragments)"
                .into(),
        );
    }
    Ok(url)
}

fn within(base: &Url, url: &Url, api: bool) -> bool {
    let path = url.path().to_ascii_lowercase();
    base.origin() == url.origin()
        && url.username().is_empty()
        && url.password().is_none()
        && if api {
            !["%2e", "%2f", "%5c", "%25"]
                .iter()
                .any(|s| path.contains(s))
                && (url.path() == base.path()
                    || url
                        .path()
                        .starts_with(&format!("{}/", base.path().trim_end_matches('/'))))
        } else {
            // Directory servers may redirect /folder to /folder/.
            url == base
                || (!base.path().ends_with('/')
                    && url.path().strip_suffix('/') == Some(base.path())
                    && url.query() == base.query()
                    && url.fragment() == base.fragment())
        }
}

pub(crate) async fn request(
    kind: &str,
    path: &str,
    args: &Value,
) -> Result<reqwest::Response, String> {
    let mut base = base(kind, path)?;
    base.set_fragment(None);
    if kind == "http"
        && base.query().is_none()
        && base.origin().ascii_serialization() == "https://github.com"
    {
        let segments: Vec<_> = base.path().trim_start_matches('/').split('/').collect();
        if segments.len() >= 5 && segments[2] == "blob" {
            let path = format!(
                "/{}/{}/{}",
                segments[0],
                segments[1],
                segments[3..].join("/")
            );
            base.set_host(Some("raw.githubusercontent.com"))
                .map_err(|e| e.to_string())?;
            base.set_path(&path);
        }
    }
    let api = kind == "serviceApi";
    let mut url = base.clone();
    if let Some(endpoint) = args["endpoint"].as_str().filter(|s| !s.is_empty()) {
        if !api
            || endpoint.starts_with('/')
            || endpoint.contains('\\')
            || Url::parse(endpoint).is_ok()
        {
            return Err("Use a relative Service API endpoint".into());
        }
        url.set_path(&format!("{}/", base.path().trim_end_matches('/')));
        url = url.join(endpoint).map_err(|e| e.to_string())?;
    }
    if !within(&base, &url, api) {
        return Err("Endpoint outside source scope".into());
    }
    let policy = reqwest::redirect::Policy::custom(move |a| {
        if a.previous().len() < 5 && within(&base, a.url(), api) {
            a.follow()
        } else {
            a.error("Redirect outside source scope or limit")
        }
    });
    let client = Client::builder()
        .redirect(policy)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let request = match args["method"].as_str().unwrap_or("GET") {
        "GET" if args.get("body").is_none() => client.get(url),
        "POST" if api => client
            .post(url)
            .header("Content-Type", "application/json")
            .body(args.get("body").unwrap_or(&Value::Null).to_string()),
        _ => return Err("Use GET or a Service API JSON POST".into()),
    };
    let request = if api {
        request
    } else {
        request
            .header(
                "Accept",
                "text/html,application/xhtml+xml",
            )
            .header("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36")
    };
    request.send().await.map_err(|e| e.to_string())
}

pub(crate) async fn bounded_body(
    response: &mut reqwest::Response,
) -> Result<Option<Vec<u8>>, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
            return Ok(None);
        }
        bytes.extend(chunk);
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_scope_allows_only_a_missing_trailing_slash() {
        let root = base("http", "http://localhost:8106/full?q=1").unwrap();
        let directory = root.join("/full/?q=1").unwrap();
        assert!(within(&root, &root, false));
        assert!(within(&root, &directory, false));
        assert!(!within(&directory, &root, false));
        for target in [
            "/full/",
            "/full/?q=2",
            "/full/?q=1#other",
            "/full/child?q=1",
            "/other/?q=1",
            "/full//?q=1",
            "http://localhost:8107/full/?q=1",
            "https://localhost:8106/full/?q=1",
            "http://user@localhost:8106/full/?q=1",
        ] {
            let url = root.join(target).unwrap();
            assert!(!within(&root, &url, false), "{target}");
            assert!(!within(&directory, &url, false), "{target}");
        }
    }

    #[test]
    fn restricts_api_scope() {
        let root = base("serviceApi", "http://localhost:8097/api").unwrap();
        for path in [
            "/api2",
            "/api/%252e",
            "/api/%2fother",
            "http://localhost:8098/api",
        ] {
            assert!(!within(&root, &root.join(path).unwrap(), true));
        }
        assert!(within(&root, &root.join("/api/data?q=1").unwrap(), true));
    }
}

#[cfg(test)]
mod fixtures {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn queries_json_api_and_get_resource() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for expected in [
                "POST /api/win_data HTTP",
                "GET /api/metrics?q=1 HTTP",
                "GET /api HTTP",
                "GET /api/ HTTP",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.windows(4).any(|s| s == b"\r\n\r\n") {
                    let mut buf = [0; 512];
                    let n = socket.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&buf[..n]);
                }
                assert!(String::from_utf8_lossy(&request).starts_with(expected));
                if expected == "GET /api HTTP" {
                    socket
                        .write_all(b"HTTP/1.0 301 Moved Permanently\r\nLocation: /api/\r\nContent-Length: 0\r\n\r\n")
                        .await
                        .unwrap();
                    continue;
                }
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 9\r\n\r\n[0.4,0.2]").await.unwrap();
            }
        });
        for (kind, args) in [
            (
                "serviceApi",
                json!({"method":"POST","endpoint":"win_data","body":{"eid":"example","win":"loss"}}),
            ),
            ("serviceApi", json!({"endpoint":"metrics?q=1"})),
            ("http", Value::Null),
        ] {
            let response = request(kind, &base, &args).await.unwrap();
            assert_eq!(response.bytes().await.unwrap().as_ref(), b"[0.4,0.2]");
        }
        server.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires PRISM_TEST_DOCUMENT_URL and PRISM_TEST_DOCUMENT_TEXT"]
    async fn live_url_document() {
        let path = std::env::var("PRISM_TEST_DOCUMENT_URL").unwrap();
        let needle = std::env::var("PRISM_TEST_DOCUMENT_TEXT").unwrap();
        let response = request("http", &path, &Value::Null)
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let media = response.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned();
        let url = response.url().clone();
        let bytes = response.bytes().await.unwrap();
        let doc = crate::url_document::Document::read(&bytes, &media, &url, &path)
            .expect("Readable document");
        assert!(!doc.missing_anchor);
        assert!(doc.text[doc.offset..]
            .chars()
            .take(8000)
            .collect::<String>()
            .contains(&needle));
    }

    #[tokio::test]
    #[ignore = "requires PRISM_TEST_VISDOM_URL pointing at an existing service"]
    async fn live_visdom_read() {
        let base = std::env::var("PRISM_TEST_VISDOM_URL").unwrap();
        let response = request(
            "serviceApi",
            &base,
            &json!({"method":"POST","endpoint":"win_data","body":{"eid":"main","win":null}}),
        )
        .await
        .unwrap();
        assert!(response.status().is_success());
        assert!(serde_json::from_slice::<Value>(&response.bytes().await.unwrap()).is_ok());
    }
}
