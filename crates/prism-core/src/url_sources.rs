use reqwest::{Client, Url};
use serde_json::Value;
use std::time::Duration;

pub(crate) fn kind(value: &str) -> bool {
    matches!(value, "http" | "serviceApi")
}

pub(crate) fn base(path: &str) -> Result<Url, String> {
    let url = Url::parse(path).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("Enter an HTTP(S) URL without credentials or a fragment".into());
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
            url == base
        }
}

pub(crate) async fn request(
    kind: &str,
    path: &str,
    args: &Value,
) -> Result<reqwest::Response, String> {
    let base = base(path)?;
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
    request.send().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricts_api_scope() {
        let root = base("http://localhost:8097/api").unwrap();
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
