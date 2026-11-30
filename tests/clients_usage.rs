//! `clients.py` 사용량 통지(`app/core/usage.py`) : 원본 `tests/character/test_usage.py` 사례
//! 가짜 OpenAI·가짜 Java를 이 PC의 임시 포트에 띄움(실제 OpenAI는 부르지 않음)

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::*;
use nyangmeong_character::backend::Backend;
use nyangmeong_character::clients::{CharacterClient, CharacterRequest, OpenAiClient};
use nyangmeong_character::config::Settings;
use nyangmeong_character::engine::BakeItem;
use nyangmeong_character::queue::{BakeQueue, BakeTask};
use nyangmeong_character::usage::{
    CallResult, ExternalApi, ExternalCall, JavaUsageReporter, UsageReporter,
};
use serde_json::{Value, json};

type Step = (String, u16, Value, u64);

#[derive(Clone, Default)]
struct FakeOpenAi {
    script: Arc<Mutex<Vec<Step>>>,
}

async fn serve_openai(State(fake): State<FakeOpenAi>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let _ = axum::body::to_bytes(request.into_body(), usize::MAX).await;
    let step = {
        let mut script = fake.script.lock().unwrap();
        let at = script
            .iter()
            .position(|(suffix, ..)| path.ends_with(suffix.as_str()));
        at.map(|at| script.remove(at))
    };
    let (status, payload, delay) = match step {
        Some((_, status, payload, delay)) => (status, payload, delay),
        None => (500, json!({"error": "스크립트 없음"}), 0),
    };
    tokio::time::sleep(Duration::from_millis(delay)).await;
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap())
        .header("content-type", "application/json")
        .body(axum::body::Body::from(payload.to_string()))
        .unwrap()
}

async fn listen(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn start(timeout_sec: &str) -> (OpenAiClient, FakeOpenAi) {
    let fake = FakeOpenAi::default();
    let base = listen(
        Router::new()
            .fallback(serve_openai)
            .with_state(fake.clone()),
    )
    .await
        + "/v1";
    let timeout = timeout_sec.to_owned();
    let settings = Settings::from_lookup(|name| match name {
        "OPENAI_API_KEY" => Some("test-key".into()),
        "OPENAI_BASE_URL" => Some(base.clone()),
        "CHARACTER_TIMEOUT_SEC" => Some(timeout.clone()),
        _ => None,
    });
    (OpenAiClient::from_settings(&settings).unwrap(), fake)
}

fn push(fake: &FakeOpenAi, suffix: &str, status: u16, payload: Value, delay_ms: u64) {
    fake.script
        .lock()
        .unwrap()
        .push((suffix.to_owned(), status, payload, delay_ms));
}

/// 원본 `IMAGE_USAGE`·`CHAT_USAGE`
fn image_reply(png: &[u8]) -> Value {
    json!({"data": [{"b64_json": STANDARD.encode(png)}], "usage": {"input_tokens": 300, "output_tokens": 50}})
}

fn chat_reply(content: &str) -> Value {
    json!({"choices": [{"message": {"content": content}}], "usage": {"prompt_tokens": 100, "completion_tokens": 20}})
}

#[derive(Default)]
struct Recorder(Mutex<Vec<ExternalCall>>);

impl UsageReporter for Recorder {
    fn record(&self, call: ExternalCall) {
        self.0.lock().unwrap().push(call);
    }
}

type Row = (
    ExternalApi,
    CallResult,
    Option<u16>,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

fn results(recorder: &Recorder) -> Vec<Row> {
    recorder
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c.api,
                c.result,
                c.http_status,
                c.input_tokens,
                c.output_tokens,
                c.fail_reason.clone(),
            )
        })
        .collect()
}

fn row(
    result: CallResult,
    status: Option<u16>,
    tokens: (Option<i64>, Option<i64>),
    reason: Option<&str>,
) -> Row {
    (
        ExternalApi::Character,
        result,
        status,
        tokens.0,
        tokens.1,
        reason.map(str::to_owned),
    )
}

fn chat_ok() -> Row {
    row(CallResult::Success, Some(200), (Some(100), Some(20)), None)
}

fn image_ok() -> Row {
    row(CallResult::Success, Some(200), (Some(300), Some(50)), None)
}

fn with_recorder(client: &OpenAiClient) -> (OpenAiClient, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::default());
    (client.with_usage(recorder.clone()), recorder)
}

fn request() -> CharacterRequest {
    CharacterRequest {
        photo: fixture("photos/exif3_900x500.png"),
        pet_se_cd: "PETC0002".into(),
        vrty_nm: None,
        colr_nm: None,
        chrc_cn: None,
    }
}

fn by_hint() -> BakeItem {
    item(5, "MYPC0004")
}

#[tokio::test]
async fn clients_usage_generate_reports_eyes_and_sheet() {
    let (client, fake) = start("5").await;
    push(&fake, "/chat/completions", 200, chat_reply("{}"), 0);
    push(
        &fake,
        "/images/edits",
        200,
        image_reply(&fixture("sheets/plain/bare.png")),
        0,
    );
    let (client, recorder) = with_recorder(&client);

    client.generate(request()).await.unwrap();

    assert_eq!(results(&recorder), [chat_ok(), image_ok()]);
}

#[tokio::test]
async fn clients_usage_failed_eyes_still_generates_and_reports_the_failure() {
    let (client, fake) = start("5").await;
    // 500은 SDK가 한 번 더 보냄 : 두 번 다 500이어도 통지는 한 건
    push(&fake, "/chat/completions", 500, json!({"error": "x"}), 0);
    push(&fake, "/chat/completions", 500, json!({"error": "x"}), 0);
    push(
        &fake,
        "/images/edits",
        200,
        image_reply(&fixture("sheets/plain/bare.png")),
        0,
    );
    let (client, recorder) = with_recorder(&client);

    client.generate(request()).await.unwrap();

    assert_eq!(
        results(&recorder),
        [
            row(
                CallResult::Fail,
                Some(500),
                (None, None),
                Some("api_error 500")
            ),
            image_ok()
        ]
    );
}

#[tokio::test]
async fn clients_usage_sheet_timeout_is_sysc0023() {
    let (client, fake) = start("0.2").await;
    push(&fake, "/chat/completions", 200, chat_reply("{}"), 0);
    push(&fake, "/images/edits", 200, image_reply(b"x"), 1000);
    push(&fake, "/images/edits", 200, image_reply(b"x"), 1000);
    let (client, recorder) = with_recorder(&client);

    assert!(client.generate(request()).await.is_err());

    assert_eq!(
        results(&recorder),
        [
            chat_ok(),
            row(CallResult::Timeout, None, (None, None), Some("timeout"))
        ]
    );
}

#[tokio::test]
async fn clients_usage_reply_without_image_is_invalid_output() {
    let (client, fake) = start("5").await;
    push(&fake, "/chat/completions", 200, chat_reply("{}"), 0);
    push(
        &fake,
        "/images/edits",
        200,
        json!({"data": [], "usage": {"input_tokens": 300, "output_tokens": 50}}),
        0,
    );
    let (client, recorder) = with_recorder(&client);

    assert!(client.generate(request()).await.is_err());

    assert_eq!(
        results(&recorder),
        [
            chat_ok(),
            row(
                CallResult::Fail,
                None,
                (Some(300), Some(50)),
                Some("invalid_output")
            )
        ]
    );
}

#[tokio::test]
async fn clients_usage_bake_status_error_reports_the_status() {
    let (client, fake) = start("5").await;
    push(
        &fake,
        "/images/edits",
        429,
        json!({"error": {"code": "rate_limit_exceeded"}}),
        0,
    );
    push(
        &fake,
        "/images/edits",
        429,
        json!({"error": {"code": "rate_limit_exceeded"}}),
        0,
    );
    let (client, recorder) = with_recorder(&client);

    let result = client
        .bake(
            &fixture("sheets/plain/bare.png"),
            "PETC0001",
            &by_hint(),
            None,
        )
        .await;

    assert!(result.is_err());
    assert_eq!(
        results(&recorder),
        [row(
            CallResult::Fail,
            Some(429),
            (None, None),
            Some("api_error 429")
        )]
    );
}

#[tokio::test]
async fn clients_usage_empty_bake_hint_is_invalid_output() {
    let (client, fake) = start("5").await;
    push(&fake, "/chat/completions", 200, chat_reply(""), 0);
    let (client, recorder) = with_recorder(&client);

    let result = client
        .describe_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await;

    assert!(result.is_err());
    assert_eq!(
        results(&recorder),
        [row(
            CallResult::Fail,
            None,
            (Some(100), Some(20)),
            Some("invalid_output")
        )]
    );
}

#[tokio::test]
async fn clients_usage_bake_hint_success_reports_tokens() {
    let (client, fake) = start("5").await;
    push(
        &fake,
        "/chat/completions",
        200,
        chat_reply("a green knitted dog sweater"),
        0,
    );
    let (client, recorder) = with_recorder(&client);

    client
        .describe_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await
        .unwrap();

    assert_eq!(results(&recorder), [chat_ok()]);
}

#[tokio::test]
async fn clients_usage_pixel_item_reports_one_call() {
    let (client, fake) = start("5").await;
    push(
        &fake,
        "/images/edits",
        200,
        image_reply(&fixture("items/hat.png")),
        0,
    );
    let (client, recorder) = with_recorder(&client);

    client
        .draw_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await
        .unwrap();

    assert_eq!(results(&recorder), [image_ok()]);
}

#[tokio::test]
async fn clients_usage_missing_choices_is_network_index_error() {
    let (client, fake) = start("5").await;
    push(&fake, "/chat/completions", 200, json!({"choices": []}), 0);
    let (client, recorder) = with_recorder(&client);

    let _ = client
        .describe_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await;

    assert_eq!(
        results(&recorder),
        [row(
            CallResult::Fail,
            None,
            (None, None),
            Some("network IndexError")
        )]
    );
}

#[tokio::test]
async fn queue_records_with_the_client_of_each_task() {
    // 요청 A·B가 같은 큐에 넣고, 큐 비우기는 한 번만 돈다
    let (client, fake) = start("5").await;
    let worn_sheet = worn("MYPC0004");
    push(&fake, "/images/edits", 200, image_reply(&worn_sheet), 0);
    push(&fake, "/images/edits", 200, image_reply(&worn_sheet), 0);
    let (client_a, recorder_a) = with_recorder(&client);
    let (client_b, recorder_b) = with_recorder(&client);
    let repo = Arc::new(FakeRepo::default());
    for sn in [1, 2] {
        repo.insert(SavedJob::new(job(sn, "PETC0001"), 3));
    }
    let queue = Arc::new(BakeQueue::<OpenAiClient, FakeRepo>::default());
    for (sn, client) in [(1, client_a), (2, client_b)] {
        queue.add(BakeTask {
            client: Arc::new(client),
            repo: repo.clone(),
            pixel_char_sn: sn,
            item_sn: 5,
            item: by_hint(),
            sheet: Some(bare()),
            pet_se_cd: Some("PETC0001".into()),
        });
    }

    queue.drain().await;

    assert_eq!(results(&recorder_a), [image_ok()]);
    assert_eq!(results(&recorder_b), [image_ok()]);
}

/// (메서드 경로, Cookie, X-Requested-With, 본문)
type JavaSeen = (String, Option<String>, Option<String>, Value);

#[derive(Clone, Default)]
struct FakeJava {
    seen: Arc<Mutex<Vec<JavaSeen>>>,
    status: Arc<Mutex<u16>>,
}

async fn serve_java(State(fake): State<FakeJava>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    fake.seen.lock().unwrap().push((
        format!("{} {}", parts.method, parts.uri.path()),
        header("cookie"),
        header("x-requested-with"),
        serde_json::from_slice(&body).unwrap_or(Value::Null),
    ));
    let status = *fake.status.lock().unwrap();
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap())
        .body(axum::body::Body::from("{}"))
        .unwrap()
}

async fn wait_for(fake: &FakeJava, count: usize) {
    for _ in 0..100 {
        if fake.seen.lock().unwrap().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn java_reporter_posts_each_call_with_the_request_cookie() {
    let java = FakeJava::default();
    *java.status.lock().unwrap() = 200;
    let base = listen(Router::new().fallback(serve_java).with_state(java.clone())).await;
    let (client, fake) = start("5").await;
    push(
        &fake,
        "/chat/completions",
        200,
        chat_reply("a green knitted dog sweater"),
        0,
    );
    let usage = JavaUsageReporter::new(
        Backend::new(&base),
        Some(HeaderValue::from_static("SESSION=abc")),
    );
    let client = client.with_usage(Arc::new(usage));

    client
        .describe_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await
        .unwrap();
    wait_for(&java, 1).await;

    let seen = java.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let (line, cookie, xrw, body) = &seen[0];
    assert_eq!(line, "POST /internal/ai/external-api-calls");
    assert_eq!(cookie.as_deref(), Some("SESSION=abc"));
    assert_eq!(xrw.as_deref(), Some("XMLHttpRequest"));
    let keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "extlApiSeCd",
            "callRsltCd",
            "rspnsMs",
            "httpSttsVl",
            "inptTknCnt",
            "otptTknCnt"
        ]
    );
    assert_eq!(body["extlApiSeCd"], "SYSC0017");
    assert_eq!(body["callRsltCd"], "SYSC0021");
    assert!(body["rspnsMs"].as_u64().is_some());
    assert_eq!(
        (
            body["httpSttsVl"].clone(),
            body["inptTknCnt"].clone(),
            body["otptTknCnt"].clone()
        ),
        (json!(200), json!(100), json!(20))
    );
}

#[tokio::test]
async fn java_reporter_without_cookie_sends_nothing_and_java_errors_do_not_fail_the_call() {
    let java = FakeJava::default();
    *java.status.lock().unwrap() = 500;
    let base = listen(Router::new().fallback(serve_java).with_state(java.clone())).await;
    let (client, fake) = start("5").await;
    push(
        &fake,
        "/chat/completions",
        200,
        chat_reply("a green knitted dog sweater"),
        0,
    );
    push(
        &fake,
        "/chat/completions",
        200,
        chat_reply("a green knitted dog sweater"),
        0,
    );

    let silent = client.with_usage(Arc::new(JavaUsageReporter::new(Backend::new(&base), None)));
    silent
        .describe_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await
        .unwrap();
    let loud = client.with_usage(Arc::new(JavaUsageReporter::new(
        Backend::new(&base),
        Some(HeaderValue::from_static("SESSION=abc")),
    )));
    // Java 500이어도 호출 결과는 그대로
    loud.describe_item(&fixture("items/hat.png"), "MYPC0004", "스웨터")
        .await
        .unwrap();
    wait_for(&java, 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let seen = java.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].1.as_deref(), Some("SESSION=abc"));
}
