//! `/api/stream-proxy`: the SSRF target policy, the relay's header and
//! redirect handling, and the error codes the player reacts to.
//!
//! Every target is an IP literal or a `localhost` name the policy refuses
//! without a lookup, so nothing here depends on DNS or the public network.

use std::net::SocketAddr;

use axum::http::header;
use axum::response::{IntoResponse, Response as UpstreamResponse};
use reqwest::{Method, StatusCode};
use serde_json::{Map, Value, json};

use crate::support::fake_danmu::FakeDanmu;
use crate::support::{
    ClosedPort, FakePlatform, LocalHttpServer, ReceivedRequest, Response, Seed, TestApp, id_of,
    with_query,
};

/// A public source URL for requests whose target checks are under test. It
/// only selects the outbound route and is never fetched.
const SOURCE: &str = "http://1.2.3.4/room";

const CREDENTIALS_REFUSED: &str = "URL credentials are not allowed";

const MANIFEST: &str = concat!(
    "#EXTM3U\n",
    "#EXT-X-VERSION:7\n",
    "#EXT-X-TARGETDURATION:2\n",
    "#EXT-X-MAP:URI=\"init.mp4\"\n",
    "#EXTINF:2.0,\n",
    "seg-1.ts\n",
    "#EXT-X-ENDLIST\n",
);

/// A loopback media origin for [`LocalHttpServer::start_with`]: an HLS
/// manifest and segment, a Range-aware media file that sets a cookie, a page
/// disguised as media, redirect chains, a redirect to the manifest, and
/// redirects to targets the proxy must refuse.
fn upstream_reply(address: SocketAddr, request: &ReceivedRequest) -> UpstreamResponse {
    let path = request.path.split('?').next().unwrap_or_default();
    if let Some(remaining) = path.strip_prefix("/hops/") {
        let remaining: u32 = remaining.parse().expect("numeric hop count");
        if remaining == 0 {
            return "landed".into_response();
        }
        return (
            StatusCode::FOUND,
            [(header::LOCATION, format!("/hops/{}", remaining - 1))],
        )
            .into_response();
    }
    match path {
        // Labelled as plain text, as many CDNs do: the proxy recognises the
        // manifest by its content and must still relay it as HLS.
        "/live/index.m3u8" => (
            [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                (header::ETAG, "\"manifest-v1\""),
            ],
            MANIFEST,
        )
            .into_response(),
        "/live/seg-1.ts" => ([(header::CONTENT_TYPE, "video/mp2t")], "segment-one").into_response(),
        "/page" => (
            [(header::CONTENT_TYPE, "video/mp4;,text/html")],
            "<script>alert(1)</script>",
        )
            .into_response(),
        "/media" => {
            let common = [
                (header::CONTENT_TYPE, "video/mp2t"),
                (header::ACCEPT_RANGES, "bytes"),
                (header::SET_COOKIE, "tracking=upstream-secret"),
            ];
            if request.header("range").is_some() {
                (
                    StatusCode::PARTIAL_CONTENT,
                    common,
                    [(header::CONTENT_RANGE, "bytes 0-1/3")],
                    "ab",
                )
                    .into_response()
            } else {
                (common, "abc").into_response()
            }
        }
        "/to-manifest" => {
            (StatusCode::FOUND, [(header::LOCATION, "/live/index.m3u8")]).into_response()
        }
        "/to-file" => (
            StatusCode::FOUND,
            [(header::LOCATION, "file:///etc/passwd")],
        )
            .into_response(),
        "/to-credentials" => (
            StatusCode::FOUND,
            [(
                header::LOCATION,
                format!("http://user:secret@{address}/media"),
            )],
        )
            .into_response(),
        "/overloaded" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The targets of the requests `upstream` received, in order.
fn paths(upstream: &LocalHttpServer) -> Vec<String> {
    upstream
        .received()
        .into_iter()
        .map(|request| request.path)
        .collect()
}

fn proxy_path(pairs: &[(&str, &str)]) -> String {
    with_query("/api/stream-proxy", pairs)
}

/// A proxy request authenticated only by its `token` query parameter, the way
/// a media element fetches it.
async fn fetch(app: &TestApp, path: &str) -> Response {
    app.send(Method::GET, path, None, None).await
}

const BAD_REQUEST: (StatusCode, &str) = (StatusCode::BAD_REQUEST, "BAD_REQUEST");
const BAD_GATEWAY: (StatusCode, &str) = (StatusCode::BAD_GATEWAY, "BAD_GATEWAY");

/// Fetch the proxy with the query `pairs` and assert the API error
/// `(status, code)` with `message`.
async fn assert_refused(
    app: &TestApp,
    pairs: &[(&str, &str)],
    (status, code): (StatusCode, &str),
    message: &str,
) {
    let response = fetch(app, &proxy_path(pairs)).await;
    assert_eq!(
        (
            response.status,
            response.error_code(),
            response.body["message"].as_str()
        ),
        (status, Some(code), Some(message)),
        "{pairs:?}: {}",
        response.text
    );
}

async fn allow_private_targets(app: &TestApp, token: &str, allow: bool) {
    let response = app
        .patch(
            "/api/config/global",
            token,
            &json!({ "stream_proxy_allow_private_targets": allow }),
        )
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(response.body["stream_proxy_allow_private_targets"], allow);
}

/// The proxied links starting with `prefix` that a rewritten manifest
/// contains, in order: whole URI lines and quoted `URI="…"` attribute values.
fn manifest_links_for(manifest: &str, prefix: &str) -> Vec<url::Url> {
    manifest
        .lines()
        .flat_map(|line| line.split('"'))
        .filter(|part| part.starts_with(prefix))
        .map(|link| url::Url::parse(&format!("http://backend{link}")).expect("valid proxy link"))
        .collect()
}

fn manifest_links(manifest: &str) -> Vec<url::Url> {
    manifest_links_for(manifest, "/api/stream-proxy?")
}

fn query_value(link: &url::Url, name: &str) -> Option<String> {
    link.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

#[tokio::test]
async fn proxy_refuses_dangerous_targets_and_relays_public_ones_by_default() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;

    let not_allowed = "Target host is not allowed";
    let only_http = "Only http/https URLs are allowed";
    for (target, message) in [
        ("file:///etc/passwd", only_http),
        ("ftp://1.2.3.4/stream.flv", only_http),
        ("http://127.0.0.1/", not_allowed),
        // Alternative IPv4 spellings are normalized before the check.
        ("http://127.1:8080/", not_allowed),
        ("http://2130706433/", not_allowed),
        ("http://0.0.0.0/", not_allowed),
        ("http://10.0.0.1/", not_allowed),
        ("http://172.16.0.1/", not_allowed),
        ("http://192.168.1.1/", not_allowed),
        ("http://100.64.0.1/", not_allowed),
        ("http://169.254.169.254/latest/meta-data/", not_allowed),
        ("http://localhost:12555/api/config/global", not_allowed),
        ("http://x.localhost/", not_allowed),
        ("http://LOCALHOST./", not_allowed),
        ("http://[::1]/", not_allowed),
        ("http://[::]/", not_allowed),
        ("http://[fc00::1]/", not_allowed),
        ("http://[fd00::1]/", not_allowed),
        ("http://[fe80::1]/", not_allowed),
        ("http://[::ffff:127.0.0.1]/", not_allowed),
        ("http://[::ffff:10.0.0.1]/", not_allowed),
        (
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            not_allowed,
        ),
        ("http://[2001:db8::1]/", not_allowed),
        // 6to4 around 127.0.0.1 and 169.254.169.254; Teredo whose client
        // is 192.168.1.1, and whose server is 10.0.0.1.
        ("http://[2002:7f00:1::1]/", not_allowed),
        ("http://[2002:a9fe:a9fe::]/latest/meta-data/", not_allowed),
        (
            "http://[2001:0:4136:e378:8000:63bf:3f57:fefe]/",
            not_allowed,
        ),
        ("http://[2001:0:a00:1:8000:63bf:f7f7:f7f7]/", not_allowed),
        // An embedded IPv4 address is never more public than the address
        // itself: IPv4-mapped, IPv4-compatible and NAT64 forms of 8.8.8.8,
        // 6to4 around 10.0.0.1, and a Teredo client of 127.0.0.1.
        ("http://[::ffff:8.8.8.8]/", not_allowed),
        ("http://[::8.8.8.8]/", not_allowed),
        ("http://[64:ff9b::808:808]/", not_allowed),
        ("http://[2002:a00:1::]/", not_allowed),
        (
            "http://[2001:0:4136:e378:8000:63bf:80ff:fffe]/",
            not_allowed,
        ),
        ("http://user:pass@1.2.3.4/", CREDENTIALS_REFUSED),
        ("not a url", "Invalid url parameter"),
    ] {
        // A valid source URL, so the target's own checks give the answer.
        let pairs = [("url", target), ("source_url", SOURCE), ("token", &token)];
        assert_refused(&app, &pairs, BAD_REQUEST, message).await;
    }

    // The source URL selects the outbound route and defaults to the target,
    // so it is held to the same scheme and credential rules.
    for (target, source) in [
        ("file:///etc/passwd", None),
        ("http://user:pass@1.2.3.4/", None),
        ("http://1.2.3.4/live.m3u8", Some("file:///etc/passwd")),
        (
            "http://1.2.3.4/live.m3u8",
            Some("http://user:pass@1.2.3.4/room"),
        ),
    ] {
        let mut pairs = vec![("url", target), ("token", token.as_str())];
        pairs.extend(source.map(|source| ("source_url", source)));
        assert_refused(&app, &pairs, BAD_REQUEST, "Invalid source URL").await;
    }
    assert_refused(&app, &[("token", &token)], BAD_REQUEST, "URL is required").await;

    // Authorization runs before any target handling.
    let refused_target = ("url", "file:///etc/passwd");
    fetch(&app, &proxy_path(&[refused_target]))
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    let read_key = app
        .create_api_key(&token, "proxy-read_only", "read_only")
        .await
        .raw;
    fetch(&app, &proxy_path(&[refused_target, ("token", &read_key)]))
        .await
        .assert_error(StatusCode::FORBIDDEN, "API_KEY_READ_ONLY");
    let full_key = app.create_api_key(&token, "proxy-full", "full").await.raw;
    let pairs = [refused_target, ("token", &full_key)];
    assert_refused(&app, &pairs, BAD_REQUEST, "Invalid source URL").await;
    // An Authorization header is authoritative over the query fallback.
    let path = proxy_path(&[refused_target, ("token", &token)]);
    app.send(Method::GET, &path, Some("invalid"), None)
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");

    // A public literal passes the check. The outbound route is a loopback
    // forward proxy, so the request never reaches the public network.
    let forward_proxy = LocalHttpServer::start(200, "relayed").await;
    let created = app
        .post(
            "/api/proxies",
            &token,
            &json!({ "name": "Loopback", "url": forward_proxy.url("") }),
        )
        .await
        .expect_status(StatusCode::CREATED);
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "proxy_route": { "kind": "proxy", "id": id_of(&created.body) } }),
    )
    .await
    .expect_status(StatusCode::OK);
    // Public IPv6 addresses, including 6to4 around 8.8.8.8 and a Teredo
    // client of 8.8.8.8.
    let public = [
        "http://[2606:4700:4700::1111]/live.flv",
        "http://[2001:4860::8888]/live.flv",
        "http://[2002:808:808::1]/live.flv",
        "http://[2001:0:4136:e378:8000:63bf:f7f7:f7f7]/live.flv",
    ];
    for target in public {
        let relayed = fetch(&app, &proxy_path(&[("url", target), ("token", &token)]))
            .await
            .expect_status(StatusCode::OK);
        assert_eq!(relayed.text, "relayed", "{target}");
    }
    assert_eq!(paths(&forward_proxy), public);

    app.shutdown().await;
}

#[tokio::test]
async fn allowing_private_targets_applies_to_the_next_request_and_manifests_stay_proxied() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let upstream = LocalHttpServer::start_with(upstream_reply).await;
    let manifest_url = upstream.url("/live/index.m3u8");
    let manifest = [("url", manifest_url.as_str()), ("token", &token)];

    assert_refused(&app, &manifest, BAD_REQUEST, "Target host is not allowed").await;
    assert!(paths(&upstream).is_empty(), "refused before connecting");

    allow_private_targets(&app, &token, true).await;
    let response = app
        .client()
        .get(app.url(&proxy_path(&manifest)))
        .send()
        .await
        .expect("fetch the manifest through the proxy");
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers().clone();
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "application/vnd.apple.mpegurl"
    );
    // A rewritten manifest embeds the caller's token, so it must not be
    // revalidated against the upstream's validators.
    assert!(headers.get(header::ETAG).is_none());
    let rewritten = TestApp::read(response).await.text;
    assert!(
        rewritten.starts_with("#EXTM3U\n#EXT-X-VERSION:7\n"),
        "{rewritten}"
    );

    let links = manifest_links(&rewritten);
    let targets: Vec<_> = links.iter().map(|link| query_value(link, "url")).collect();
    assert_eq!(
        targets,
        [
            Some(upstream.url("/live/init.mp4")),
            Some(upstream.url("/live/seg-1.ts"))
        ],
        "{rewritten}"
    );
    for link in &links {
        assert_eq!(query_value(link, "token").as_deref(), Some(token.as_str()));
        assert_eq!(
            query_value(link, "source_url").as_deref(),
            Some(manifest_url.as_str())
        );
    }
    // The player follows a link as-is, with no Authorization header.
    let segment = fetch(&app, &links[1][url::Position::BeforePath..])
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(segment.text, "segment-one");
    assert_eq!(paths(&upstream), ["/live/index.m3u8", "/live/seg-1.ts"]);

    // A manifest reached through a redirect resolves its links against the
    // URL it was finally served from.
    let redirected = upstream.url("/to-manifest");
    let rewritten = fetch(
        &app,
        &proxy_path(&[("url", &redirected), ("token", &token)]),
    )
    .await
    .expect_status(StatusCode::OK)
    .text;
    let targets: Vec<_> = manifest_links(&rewritten)
        .iter()
        .map(|link| query_value(link, "url"))
        .collect();
    assert_eq!(
        targets,
        [
            Some(upstream.url("/live/init.mp4")),
            Some(upstream.url("/live/seg-1.ts"))
        ],
        "{rewritten}"
    );
    assert_eq!(paths(&upstream)[2..], ["/to-manifest", "/live/index.m3u8"]);

    // Only media is converted. The player sees no more than the status: one
    // that says the link expired is kept, and 503 would mean that this server
    // is converting too much.
    for (target, conversion, status) in [
        ("/gone", "h264", StatusCode::NOT_FOUND),
        ("/overloaded", "h264", StatusCode::BAD_GATEWAY),
        ("/gone", "av1", StatusCode::BAD_REQUEST),
    ] {
        let target = upstream.url(target);
        let pairs = [("url", target.as_str()), ("convert", conversion)];
        let path = format!("{}&token={token}", proxy_path(&pairs));
        assert_eq!(fetch(&app, &path).await.status, status, "{path}");
    }

    allow_private_targets(&app, &token, false).await;
    assert_refused(&app, &manifest, BAD_REQUEST, "Target host is not allowed").await;
    assert_eq!(paths(&upstream).len(), 6, "refused again without a restart");

    app.shutdown().await;
}

/// A forward proxy for [`LocalHttpServer::start_with`] standing in for every
/// public origin: an HLS manifest for `*.m3u8`, two bytes of three for a
/// ranged request, and on `/redirect` a redirect to a loopback target the
/// relay must refuse.
fn forward_proxy_reply(_: SocketAddr, request: &ReceivedRequest) -> UpstreamResponse {
    let target = url::Url::parse(&request.path).expect("an absolute-form proxy request");
    if target.path() == "/redirect" {
        return (
            StatusCode::FOUND,
            [(header::LOCATION, "http://127.0.0.1/private")],
        )
            .into_response();
    }
    if target.path().ends_with(".m3u8") {
        return (
            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
            "#EXTM3U\n#EXTINF:2.0,\nsegment.ts\n",
        )
            .into_response();
    }
    if request.header("range").is_some() {
        return (
            StatusCode::PARTIAL_CONTENT,
            [(header::CONTENT_RANGE, "bytes 0-1/3")],
            "ab",
        )
            .into_response();
    }
    "abc".into_response()
}

/// Save a proxy for `server` and return its route.
async fn saved_proxy_route(
    app: &TestApp,
    token: &str,
    name: &str,
    server: &LocalHttpServer,
    login: Option<(&str, &str)>,
) -> Value {
    let mut body = json!({ "name": name, "url": server.url("") });
    if let Some((username, password)) = login {
        body["username"] = json!(username);
        body["password"] = json!(password);
    }
    let created = app.post("/api/proxies", token, &body).await.created();
    json!({ "kind": "proxy", "id": id_of(&created) })
}

/// The relay takes the route of whoever owns the source URL (a registered
/// streamer, else its platform, else the global setting) and sends the
/// saved proxy's login. Every target is a public literal and every request
/// ends at a loopback forward proxy, so nothing leaves the machine.
#[tokio::test]
async fn a_saved_proxy_carries_relayed_media_by_the_source_urls_owner_and_redirects_stay_checked() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let global = LocalHttpServer::start_with(forward_proxy_reply).await;
    let platform = LocalHttpServer::start_with(forward_proxy_reply).await;
    let streamer = LocalHttpServer::start_with(forward_proxy_reply).await;
    let global_route =
        saved_proxy_route(&app, &token, "Global", &global, Some(("user", "pass"))).await;
    let platform_route = saved_proxy_route(&app, &token, "Platform", &platform, None).await;
    let streamer_route = saved_proxy_route(&app, &token, "Streamer", &streamer, None).await;
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "proxy_route": global_route }),
    )
    .await
    .ok();
    const BILIBILI: &str = "/api/config/platforms/platform-bilibili";
    let mut bilibili = app.get_ok(BILIBILI, &token).await;
    bilibili["proxy_route"] = platform_route.clone();
    app.put(BILIBILI, &token, &bilibili).await.ok();
    app.create_disabled_streamer(
        &token,
        json!({
            "name": "Routed streamer",
            "url": "https://live.bilibili.com/9300",
            "streamer_specific_config": { "proxy_route": streamer_route },
        }),
    )
    .await;

    // A web manifest: links address the web server's `/stream-proxy`, keep
    // the source URL and never carry the backend token.
    let manifest = "http://8.8.8.8/live.m3u8";
    let response = fetch(
        &app,
        &proxy_path(&[
            ("url", manifest),
            ("source_url", SOURCE),
            ("web", "true"),
            ("token", &token),
        ]),
    )
    .await
    .expect_status(StatusCode::OK);
    assert_eq!(
        response.header(header::CACHE_CONTROL),
        Some("private, no-store")
    );
    let received = global.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].path, manifest);
    assert_eq!(
        received[0].header("proxy-authorization"),
        Some("Basic dXNlcjpwYXNz")
    );
    let rewritten = response.text;
    assert!(!rewritten.contains("token="), "{rewritten}");
    assert!(!rewritten.contains("/api/"), "{rewritten}");
    let segment = rewritten
        .lines()
        .find(|line| line.starts_with("/stream-proxy?"))
        .unwrap_or_else(|| panic!("no proxied segment in {rewritten}"));
    let link = url::Url::parse(&format!("http://web{segment}")).expect("valid proxy link");
    assert_eq!(query_value(&link, "source_url").as_deref(), Some(SOURCE));

    // The web server forwards the link to the API with its own credential.
    let response = app
        .client()
        .get(app.url(&format!("/api{segment}&token={token}")))
        .header(header::RANGE, "bytes=0-1")
        .send()
        .await
        .expect("fetch the segment through the proxy");
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 0-1/3");
    assert_eq!(TestApp::read(response).await.text, "ab");
    assert_eq!(paths(&global), [manifest, "http://8.8.8.8/segment.ts"]);

    // An unregistered room takes its platform's route; a registered
    // streamer's room takes the streamer's.
    for (source, server) in [
        ("https://live.bilibili.com/9399", &platform),
        ("https://live.bilibili.com/9300", &streamer),
    ] {
        let pairs = [
            ("url", "http://8.8.8.8/media"),
            ("source_url", source),
            ("token", &token),
        ];
        let relayed = fetch(&app, &proxy_path(&pairs))
            .await
            .expect_status(StatusCode::OK);
        assert_eq!(relayed.text, "abc", "{source}");
        assert_eq!(paths(server), ["http://8.8.8.8/media"], "{source}");
    }
    assert_eq!(paths(&global).len(), 2);

    // A redirect from behind the proxy is held to the target policy too.
    let pairs = [("url", "http://8.8.8.8/redirect"), ("token", &token)];
    assert_refused(&app, &pairs, BAD_REQUEST, "Target host is not allowed").await;
    assert_eq!(
        paths(&global)[2..],
        ["http://8.8.8.8/redirect"],
        "the redirect target is never fetched"
    );

    // A changed route applies to the next request.
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "proxy_route": platform_route }),
    )
    .await
    .ok();
    let pairs = [("url", "http://8.8.8.8/next"), ("token", &token)];
    fetch(&app, &proxy_path(&pairs))
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(
        paths(&platform),
        ["http://8.8.8.8/media", "http://8.8.8.8/next"]
    );
    assert_eq!(paths(&global).len(), 3);

    app.shutdown().await;
}

#[tokio::test]
async fn redirects_are_rechecked_at_every_hop_and_capped_at_five() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let upstream = LocalHttpServer::start_with(upstream_reply).await;
    allow_private_targets(&app, &token, true).await;
    let proxied = async |path: &str, expected: (StatusCode, &str), message: &str| {
        let url = upstream.url(path);
        assert_refused(&app, &[("url", &url), ("token", &token)], expected, message).await;
    };

    // Allowing private targets relaxes only the address check.
    let credentialed = format!("http://user:secret@{}/media", upstream.address());
    let pairs = [
        ("url", credentialed.as_str()),
        ("source_url", SOURCE),
        ("token", &token),
    ];
    assert_refused(&app, &pairs, BAD_REQUEST, CREDENTIALS_REFUSED).await;
    assert!(paths(&upstream).is_empty());

    let landing = upstream.url("/hops/5");
    let followed = fetch(&app, &proxy_path(&[("url", &landing), ("token", &token)]))
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(followed.text, "landed");
    let hops = |from: u32, to: u32| (to..=from).rev().map(|n| format!("/hops/{n}"));
    assert_eq!(
        paths(&upstream),
        hops(5, 0).collect::<Vec<_>>(),
        "the request and five redirects"
    );

    proxied("/hops/6", BAD_GATEWAY, "Too many upstream redirects").await;
    assert_eq!(
        paths(&upstream)[6..],
        hops(6, 1).collect::<Vec<_>>(),
        "the sixth redirect is not followed"
    );

    proxied("/to-file", BAD_REQUEST, "Only http/https URLs are allowed").await;
    proxied("/to-credentials", BAD_REQUEST, CREDENTIALS_REFUSED).await;
    assert!(
        !paths(&upstream).contains(&"/media".to_string()),
        "a refused redirect target is never fetched"
    );

    let closed = ClosedPort::reserve();
    let unreachable = closed.url("/live.m3u8");
    let pairs = [("url", unreachable.as_str()), ("token", &token)];
    assert_refused(&app, &pairs, BAD_GATEWAY, "Proxy request failed").await;

    app.shutdown().await;
}

#[tokio::test]
async fn relay_never_serves_an_upstream_page_as_a_document() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let upstream = LocalHttpServer::start_with(upstream_reply).await;
    allow_private_targets(&app, &token, true).await;
    let page_url = upstream.url("/page");

    let response = fetch(&app, &proxy_path(&[("url", &page_url), ("token", &token)]))
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(
        response.headers[header::CONTENT_TYPE],
        "application/octet-stream"
    );
    assert_eq!(response.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(response.headers[header::CONTENT_SECURITY_POLICY], "sandbox");

    app.shutdown().await;
}

#[tokio::test]
async fn relay_forwards_only_safe_headers_ranges_and_hls_hints_and_rejects_bad_parameters() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let upstream = LocalHttpServer::start_with(upstream_reply).await;
    allow_private_targets(&app, &token, true).await;
    let media_url = upstream.url("/media");

    let custom = json!({
        "Referer": "https://live.example/room", "User-Agent": "TestPlayer/1.0", "Cookie": "cdn=1",
        "Host": "evil.example", "Connection": "close", "Keep-Alive": "timeout=5",
        "Proxy-Authorization": "Basic c2VjcmV0", "Transfer-Encoding": "chunked",
        "TE": "trailers", "Trailer": "Expires", "Upgrade": "websocket",
    })
    .to_string();
    let response = app
        .client()
        .get(app.url(&proxy_path(&[("url", &media_url), ("headers", &custom)])))
        .bearer_auth(&token)
        .header(header::RANGE, "bytes=0-1")
        .header(header::COOKIE, "srec_session=browser-secret")
        .header(header::ORIGIN, "http://player.example")
        .send()
        .await
        .expect("fetch media through the proxy");
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    let headers = response.headers().clone();
    assert_eq!(headers[header::CONTENT_RANGE], "bytes 0-1/3");
    assert_eq!(headers[header::ACCEPT_RANGES], "bytes");
    assert_eq!(headers[header::CONTENT_TYPE], "video/mp2t");
    assert!(headers.get(header::SET_COOKIE).is_none());
    let exposed = headers[header::ACCESS_CONTROL_EXPOSE_HEADERS]
        .to_str()
        .expect("ASCII header");
    assert!(
        exposed.to_ascii_lowercase().contains("content-range"),
        "{exposed}"
    );
    assert_eq!(TestApp::read(response).await.text, "ab");

    let requests = upstream.received();
    assert_eq!(requests.len(), 1);
    let received = &requests[0];
    let host = upstream.address().to_string();
    // Only the custom cookie: the caller's own cookie and bearer token stay
    // with the backend. Hop-by-hop and proxy headers are dropped.
    for (name, expected) in [
        ("referer", Some("https://live.example/room")),
        ("user-agent", Some("TestPlayer/1.0")),
        ("cookie", Some("cdn=1")),
        ("range", Some("bytes=0-1")),
        ("host", Some(host.as_str())),
        ("authorization", None),
        ("proxy-authorization", None),
        ("connection", None),
        ("keep-alive", None),
        ("transfer-encoding", None),
        ("te", None),
        ("trailer", None),
        ("upgrade", None),
    ] {
        assert_eq!(received.header(name), expected, "{name}");
    }

    let too_many: Map<String, Value> = (0..65)
        .map(|index| (format!("X-Header-{index}"), Value::from("1")))
        .collect();
    let too_many = Value::Object(too_many).to_string();
    let pairs = [
        ("url", media_url.as_str()),
        ("headers", &too_many),
        ("token", &token),
    ];
    assert_refused(&app, &pairs, BAD_REQUEST, "Too many custom headers").await;
    assert_eq!(paths(&upstream).len(), 1);

    // Low-latency HLS hints are accepted; they address the proxy, not the
    // origin.
    for skip in ["YES", "v2"] {
        let path = proxy_path(&[
            ("url", &media_url),
            ("token", &token),
            ("_HLS_msn", "7"),
            ("_HLS_part", "1"),
            ("_HLS_skip", skip),
        ]);
        let response = fetch(&app, &path).await.expect_status(StatusCode::OK);
        assert_eq!(response.text, "abc");
    }
    assert_eq!(paths(&upstream), ["/media", "/media", "/media"]);

    for invalid in [
        ("_HLS_skip", "foo"),
        ("_HLS_msn", "-1"),
        ("_HLS_part", "x"),
        ("stream", "-1"),
        ("unknown", "1"),
    ] {
        let path = proxy_path(&[("url", &media_url), ("token", &token), invalid]);
        assert_eq!(
            fetch(&app, &path).await.status,
            StatusCode::BAD_REQUEST,
            "{invalid:?}"
        );
    }
    assert_eq!(paths(&upstream).len(), 3);

    app.shutdown().await;
}

/// A CDN that hands out a session with its manifest and refuses media without
/// it, as TwitCasting's does.
#[tokio::test]
async fn cookies_the_cdn_sets_stay_in_the_proxy_and_belong_to_one_playback() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    allow_private_targets(&app, &token, true).await;
    let cdn = LocalHttpServer::start_with(|_, request| match request.path.as_str() {
        "/live/index.m3u8" => (
            [
                (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
                (
                    header::SET_COOKIE,
                    "ssid=issued; Path=/live; Max-Age=600; HttpOnly",
                ),
            ],
            MANIFEST,
        )
            .into_response(),
        _ if request
            .header("cookie")
            .is_some_and(|cookies| cookies.split("; ").any(|cookie| cookie == "ssid=issued")) =>
        {
            ([(header::CONTENT_TYPE, "video/mp2t")], "segment-one").into_response()
        }
        _ => StatusCode::UNAUTHORIZED.into_response(),
    })
    .await;
    let manifest = cdn.url("/live/index.m3u8");
    let headers = json!({ "Cookie": "login=own; ssid=stale" }).to_string();

    let rewritten = fetch(
        &app,
        &proxy_path(&[
            ("url", &manifest),
            ("headers", &headers),
            ("source_url", SOURCE),
            ("token", &token),
        ]),
    )
    .await
    .expect_status(StatusCode::OK);
    assert_eq!(rewritten.header(header::SET_COOKIE), None);
    assert!(!rewritten.text.contains("issued"), "{}", rewritten.text);

    let links = manifest_links(&rewritten.text);
    let segment = &links[1][url::Position::BeforePath..];
    let played = fetch(&app, segment).await.expect_status(StatusCode::OK);
    assert_eq!(played.text, "segment-one");
    assert_eq!(
        cdn.received()[1].header("cookie"),
        Some("login=own; ssid=issued")
    );

    // The same segment requested for another source or with another login does
    // not borrow the session.
    let target = cdn.url("/live/seg-1.ts");
    let other_login = json!({ "Cookie": "login=other" }).to_string();
    for (source, headers) in [("http://1.2.3.4/other", &headers), (SOURCE, &other_login)] {
        fetch(
            &app,
            &proxy_path(&[
                ("url", &target),
                ("headers", headers),
                ("source_url", source),
                ("token", &token),
            ]),
        )
        .await
        .expect_status(StatusCode::UNAUTHORIZED);
    }

    app.shutdown().await;
}

#[tokio::test]
async fn unknown_playback_handles_return_the_codes_the_player_renews_on() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let media = "http://127.0.0.1:9/live/seg-1.ts";
    let managed = [
        ("playback_handle", "unknown-handle"),
        ("stream", "0"),
        ("url", media),
        ("token", token.as_str()),
    ];

    fetch(&app, &proxy_path(&managed))
        .await
        .assert_error(StatusCode::GONE, "PLAYBACK_CONTEXT_EXPIRED");

    // A managed request carries the context's own headers and source only.
    for extra in [("headers", "{}"), ("source_url", "http://127.0.0.1/room")] {
        let pairs = [&managed[..], &[extra]].concat();
        let message = "Managed playback cannot contain client headers or a source URL";
        assert_refused(&app, &pairs, BAD_REQUEST, message).await;
    }
    // Each of the handle, the stream and the URL is required.
    for missing in 0..3 {
        let mut pairs = managed.to_vec();
        pairs.remove(missing);
        let message = "Managed playback requires a playback handle, stream and URL";
        assert_refused(&app, &pairs, BAD_REQUEST, message).await;
    }

    let renew = app
        .post(
            "/api/parse/playback/renew",
            &token,
            &json!({ "playback_handle": "unknown-handle" }),
        )
        .await;
    renew.assert_error(StatusCode::GONE, "PLAYBACK_CONTEXT_EXPIRED");
    let extra_field = app
        .post(
            "/api/parse/playback/renew",
            &token,
            &json!({ "playback_handle": "unknown-handle", "url": media }),
        )
        .await;
    assert_eq!(extra_field.status, StatusCode::UNPROCESSABLE_ENTITY);

    app.shutdown().await;
}

/// Rewritten links in a managed HLS manifest must be accepted by the proxy
/// itself: allowed origins keep `playback_handle` + `stream` without
/// `source_url`/`headers`, while other origins fall back to a plain relay URL
/// carrying `source_url` and never receive the account's cookies.
#[tokio::test]
async fn managed_hls_manifest_links_relay_segments_without_leaking_credentials_cross_origin() {
    let fake = FakePlatform::start().await;
    let other_cdn = LocalHttpServer::start_with(|_, request| match request.path.as_str() {
        "/external.m4s" => (
            [(header::CONTENT_TYPE, "video/iso.segment")],
            "external-seg",
        )
            .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    })
    .await;
    let external_url = other_cdn.url("/external.m4s");
    let manifest_body = format!(
        "#EXTM3U\n\
         #EXT-X-VERSION:7\n\
         #EXT-X-TARGETDURATION:1\n\
         #EXT-X-MAP:URI=\"init.m4s\"\n\
         #EXTINF:1.0,\n\
         seg-1.m4s\n\
         #EXTINF:1.0,\n\
         {external_url}\n"
    );
    let primary_cdn = LocalHttpServer::start_with(move |_, request| {
        let manifest_body = manifest_body.clone();
        match request.path.as_str() {
            "/live/index.m3u8" => (
                [
                    (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
                    (header::SET_COOKIE, "edge=cdn; Path=/live; Max-Age=600"),
                ],
                manifest_body,
            )
                .into_response(),
            "/live/init.m4s" => (
                [(header::CONTENT_TYPE, "video/iso.segment")],
                "init-section",
            )
                .into_response(),
            "/live/seg-1.m4s" => (
                [(header::CONTENT_TYPE, "video/iso.segment")],
                "media-segment",
            )
                .into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    })
    .await;
    let manifest_url = primary_cdn.url("/live/index.m3u8");

    let room = fake.room("managed-hls");
    room.set_live(
        room.live("Managed HLS")
            .header("Referer", "https://fake.invalid/")
            .stream(json!({
                "url": manifest_url,
                "format": "hls",
                "media": "fmp4",
                "quality": "origin",
                "bitrate": 1_000_000,
            })),
    );

    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    allow_private_targets(&app, &token, true).await;
    let account = app
        .select_account(&token, "platform-fake", "session=managed-hls-secret")
        .await;

    let parsed = app
        .post("/api/parse", &token, &json!({ "url": room.url() }))
        .await
        .expect_status(StatusCode::OK)
        .body;
    let handle = parsed["playback"]["handle"]
        .as_str()
        .expect("managed playback handle");
    let stream_index = parsed["playback"]["streams"]
        .as_array()
        .expect("managed streams")
        .iter()
        .position(|stream| stream["url"].as_str() == Some(manifest_url.as_str()))
        .expect("HLS stream index")
        .to_string();

    let rewritten = fetch(
        &app,
        &proxy_path(&[
            ("url", manifest_url.as_str()),
            ("playback_handle", handle),
            ("stream", stream_index.as_str()),
            ("token", token.as_str()),
        ]),
    )
    .await
    .expect_status(StatusCode::OK);
    assert_eq!(
        rewritten.header(header::CONTENT_TYPE),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(
        rewritten.header(header::CACHE_CONTROL),
        Some("private, no-store")
    );
    assert_eq!(
        rewritten.header(header::REFERRER_POLICY),
        Some("no-referrer")
    );

    let links = manifest_links(&rewritten.text);
    assert_eq!(links.len(), 3, "{}", rewritten.text);
    for (link, expected_target, expected_body) in [
        (&links[0], primary_cdn.url("/live/init.m4s"), "init-section"),
        (
            &links[1],
            primary_cdn.url("/live/seg-1.m4s"),
            "media-segment",
        ),
    ] {
        assert_eq!(
            query_value(link, "url").as_deref(),
            Some(expected_target.as_str())
        );
        assert_eq!(
            query_value(link, "playback_handle").as_deref(),
            Some(handle)
        );
        assert_eq!(
            query_value(link, "stream").as_deref(),
            Some(stream_index.as_str())
        );
        assert_eq!(query_value(link, "token").as_deref(), Some(token.as_str()));
        assert!(query_value(link, "source_url").is_none(), "{link}");
        assert!(query_value(link, "headers").is_none(), "{link}");

        let segment = fetch(&app, &link[url::Position::BeforePath..])
            .await
            .expect_status(StatusCode::OK);
        assert_eq!(segment.text, expected_body);
    }

    let cross_origin = &links[2];
    assert_eq!(
        query_value(cross_origin, "url").as_deref(),
        Some(external_url.as_str())
    );
    assert!(query_value(cross_origin, "playback_handle").is_none());
    assert!(query_value(cross_origin, "stream").is_none());
    assert_eq!(
        query_value(cross_origin, "source_url").as_deref(),
        Some(room.url())
    );
    let external = fetch(&app, &cross_origin[url::Position::BeforePath..])
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(external.text, "external-seg");

    let primary_requests = primary_cdn.received();
    assert_eq!(primary_requests.len(), 3, "{primary_requests:?}");
    // The CDN gets back the cookie it set with the manifest, next to the
    // account's.
    for (request, cookies) in primary_requests.iter().zip([
        "session=managed-hls-secret",
        "session=managed-hls-secret; edge=cdn",
        "session=managed-hls-secret; edge=cdn",
    ]) {
        assert_eq!(request.header("cookie"), Some(cookies));
        assert_eq!(request.header("referer"), Some("https://fake.invalid/"));
    }
    let other_requests = other_cdn.received();
    assert_eq!(other_requests.len(), 1, "{other_requests:?}");
    assert_eq!(other_requests[0].header("cookie"), None);
    assert_eq!(other_requests[0].header("referer"), None);

    // Web BFF mode emits `/stream-proxy` links without tokens and still omits
    // `source_url` on managed links so the web proxy accepts them.
    let web_rewritten = app
        .send(
            Method::GET,
            &proxy_path(&[
                ("url", manifest_url.as_str()),
                ("playback_handle", handle),
                ("stream", stream_index.as_str()),
                ("web", "true"),
            ]),
            Some(&token),
            None,
        )
        .await
        .expect_status(StatusCode::OK)
        .text;
    assert!(!web_rewritten.contains("token="), "{web_rewritten}");
    assert!(!web_rewritten.contains("/api/"), "{web_rewritten}");
    let web_links = manifest_links_for(&web_rewritten, "/stream-proxy?");
    assert_eq!(web_links.len(), 3, "{web_rewritten}");
    for link in &web_links[..2] {
        assert_eq!(
            query_value(link, "playback_handle").as_deref(),
            Some(handle)
        );
        assert_eq!(
            query_value(link, "stream").as_deref(),
            Some(stream_index.as_str())
        );
        assert!(query_value(link, "source_url").is_none(), "{link}");
        assert!(query_value(link, "headers").is_none(), "{link}");
    }
    assert!(query_value(&web_links[2], "playback_handle").is_none());
    assert_eq!(
        query_value(&web_links[2], "source_url").as_deref(),
        Some(room.url())
    );

    // Authenticated extraction may echo account cookies. Anonymous
    // extraction can still supply an independent guest cookie to the CDN.
    for (extraction, extracted_cookie, room_cookie, media_cookie) in [
        (
            true,
            "session=managed-hls-secret",
            Some("session=managed-hls-secret"),
            None,
        ),
        (false, "session=guest", None, Some("session=guest")),
    ] {
        room.set_live(
            room.live("Managed HLS")
                .header("Cookie", extracted_cookie)
                .stream(json!({
                    "url": manifest_url,
                    "format": "hls",
                    "media": "fmp4",
                    "quality": "origin"
                })),
        );
        app.set_platform_selection(
            &token,
            "platform-fake",
            json!({
                "mode": "fixed", "credential_id": id_of(&account),
                "usage": {"extraction": extraction, "media": false, "danmu": true},
            }),
        )
        .await;
        let parsed = app
            .post("/api/parse", &token, &json!({ "url": room.url() }))
            .await
            .ok();
        let new_handle = parsed["playback"]["handle"].as_str().unwrap();
        let rewritten = fetch(
            &app,
            &proxy_path(&[
                ("url", manifest_url.as_str()),
                ("playback_handle", new_handle),
                ("stream", stream_index.as_str()),
                ("token", token.as_str()),
            ]),
        )
        .await
        .expect_status(StatusCode::OK);
        assert_eq!(
            primary_cdn.received().last().unwrap().header("cookie"),
            media_cookie
        );
        let segment = &manifest_links(&rewritten.text)[1];
        fetch(&app, &segment[url::Position::BeforePath..])
            .await
            .expect_status(StatusCode::OK);
        let segment_cookie = media_cookie.map_or_else(
            || "edge=cdn".to_owned(),
            |guest| format!("{guest}; edge=cdn"),
        );
        assert_eq!(
            primary_cdn.received().last().unwrap().header("cookie"),
            Some(segment_cookie.as_str())
        );
        assert_eq!(
            fake.requests_to(&room, "status")
                .last()
                .unwrap()
                .header("cookie"),
            room_cookie
        );
    }

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playback_inherits_the_account_and_its_usage_independently() {
    let fake = FakePlatform::start().await;
    let room = fake.room("layered-usage");
    let danmu = FakeDanmu::of(&room);
    let cdn = LocalHttpServer::start_with(upstream_reply).await;
    let media_url = cdn.url("/live/seg-1.ts");
    room.set_live(room.live("Layered").stream(json!({
        "url": media_url, "format": "hls", "media": "ts", "quality": "origin",
    })));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    allow_private_targets(&app, &token, true).await;
    let account = app
        .select_account(&token, "platform-fake", "session=platform")
        .await;
    let other = app
        .post(
            "/api/credentials/profiles",
            &token,
            &json!({
                "platform_id": "platform-fake", "label": "Preview", "enabled": true,
                "material": {"cookies": "session=preview"},
            }),
        )
        .await
        .ok();
    let all = json!({"extraction": true, "media": true, "danmu": true});
    app.set_platform_selection(
        &token,
        "platform-fake",
        json!({"mode": "fixed", "credential_id": id_of(&account), "usage": all}),
    )
    .await;
    let template = app
        .post(
            "/api/templates",
            &token,
            &json!({
                "name": "Chat only",
                "platform_overrides": {
                    "fake": {"credential_selection": {
                        "mode": "inherit",
                        "usage": {"extraction": false, "media": false, "danmu": true},
                    }},
                    "huya": {"credential_selection": {"mode": "none"}},
                },
            }),
        )
        .await
        .created();
    let streamer = app
        .create_disabled_streamer(
            &token,
            json!({"name": "Layered", "url": room.url(), "template_id": id_of(&template)}),
        )
        .await;
    let set_streamer = async |selection: Value| {
        app.put(
            &format!("/api/streamers/{}", id_of(&streamer)),
            &token,
            &json!({"streamer_specific_config": {"credential_selection": selection}}),
        )
        .await
        .ok();
    };

    let preview =
        async |body: Value, extraction: Option<&str>, media: Option<&str>, chat: Option<&str>| {
            let parsed = app.post("/api/parse", &token, &body).await.ok();
            let playback = &parsed["playback"];
            assert_eq!(playback["streams"][1]["url"], media_url);
            assert_eq!(
                fake.requests_to(&room, "status")
                    .last()
                    .unwrap()
                    .header("cookie"),
                extraction
            );
            let path = proxy_path(&[
                ("url", &media_url),
                ("playback_handle", playback["handle"].as_str().unwrap()),
                ("stream", "1"),
                ("token", &token),
            ]);
            fetch(&app, &path).await.expect_status(StatusCode::OK);
            assert_eq!(cdn.received().last().unwrap().header("cookie"), media);

            let socket_path = with_query(
                "/api/parse/danmu/ws",
                &[
                    ("handle", parsed["danmu_handle"].as_str().unwrap()),
                    ("token", &token),
                ],
            );
            let next = danmu.connections() + 1;
            let mut socket = app.connect_socket(&socket_path, None).await;
            danmu.wait_for_connection(next).await;
            assert_eq!(danmu.cookies().as_deref(), chat);
            socket.close(None).await.expect("close the socket");
            path
        };

    let source = json!({"url": room.url()});
    let platform = Some("session=platform");
    let alternate = Some("session=preview");
    preview(source.clone(), None, None, platform).await;
    // A one-off account and a saved pool both inherit the template's usage.
    preview(
        json!({"url": room.url(), "credential_id": id_of(&other)}),
        None,
        None,
        alternate,
    )
    .await;
    set_streamer(json!({"mode": "pool", "credential_ids": [id_of(&other)]})).await;
    preview(source.clone(), None, None, alternate).await;

    set_streamer(json!({"mode": "inherit", "usage": all})).await;
    let old_path = preview(source.clone(), platform, platform, platform).await;
    set_streamer(json!({"mode": "inherit"})).await;
    fetch(&app, &old_path)
        .await
        .assert_error(StatusCode::CONFLICT, "PLAYBACK_RENEWAL_REQUIRED");
    preview(source.clone(), None, None, platform).await;

    app.put(
        &format!("/api/templates/{}", id_of(&template)),
        &token,
        &json!({"platform_overrides": {"fake": {"credential_selection": {"mode": "inherit"}}}}),
    )
    .await
    .ok();
    preview(source.clone(), platform, platform, platform).await;
    set_streamer(json!({"mode": "inherit", "usage": {
        "extraction": false, "media": true, "danmu": false,
    }}))
    .await;
    preview(source, None, platform, None).await;

    app.shutdown().await;
}
