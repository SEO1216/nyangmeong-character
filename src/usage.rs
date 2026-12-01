//! `app/core/usage.py` : 외부 API 사용량 통지 (Java `POST /internal/ai/external-api-calls`, FN-ADM-112-01·02)
//! - 정본 백엔드 docs/api/global.md ExternalApiCallRequest
//! - 통지 실패는 사용자 응답과 무관 : 기다리지 않고 경고 로그만
//! - 요청마다 그 요청의 쿠키로 만든 통지기를 주입 : 요청을 넘는 작업(굽기 큐)에서 회원이 섞이지 않게

use std::sync::Arc;
use std::time::Instant;

use axum::http::{HeaderValue, Method, header};
use serde_json::{Map, Value, json};

use crate::backend::Backend;
use crate::logs;

const LOGGER: &str = "app.core.usage";
pub const PATH: &str = "/internal/ai/external-api-calls";
/// 통지 한 건의 제한 시간 : 사용자 응답과 따로 돌아 길게 잡지 않음
pub const TIMEOUT_SEC: f64 = 5.0;
/// EXTL_API_CALL_LOG.FAIL_RSN 길이
pub const FAIL_REASON_MAX: usize = 1000;

/// 외부API구분 SYSG05
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalApi {
    Chat,
    Classify,
    Ocr,
    Character,
    Pdf,
}

impl ExternalApi {
    pub fn code(self) -> &'static str {
        match self {
            Self::Chat => "SYSC0015",
            Self::Classify => "SYSC0024",
            Self::Ocr => "SYSC0016",
            Self::Character => "SYSC0017",
            Self::Pdf => "SYSC0025",
        }
    }
}

/// 호출결과 SYSG06
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallResult {
    Success,
    Fail,
    Timeout,
}

impl CallResult {
    pub fn code(self) -> &'static str {
        match self {
            Self::Success => "SYSC0021",
            Self::Fail => "SYSC0022",
            Self::Timeout => "SYSC0023",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalCall {
    pub api: ExternalApi,
    pub result: CallResult,
    pub rspns_ms: u64,
    pub http_status: Option<u16>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub fail_reason: Option<String>,
}

impl ExternalCall {
    /// 값 없는 칸은 보내지 않음 : callDt는 Java 저장 시각
    pub fn body(&self) -> Value {
        let mut body = Map::new();
        body.insert("extlApiSeCd".into(), json!(self.api.code()));
        body.insert("callRsltCd".into(), json!(self.result.code()));
        body.insert("rspnsMs".into(), json!(self.rspns_ms));
        if let Some(status) = self.http_status {
            body.insert("httpSttsVl".into(), json!(status));
        }
        if let Some(tokens) = self.input_tokens {
            body.insert("inptTknCnt".into(), json!(tokens));
        }
        if let Some(tokens) = self.output_tokens {
            body.insert("otptTknCnt".into(), json!(tokens));
        }
        // `fail_reason[:FAIL_REASON_MAX] if fail_reason else None` : 빈 글은 보내지 않음
        if let Some(reason) = self.fail_reason.as_deref().filter(|r| !r.is_empty()) {
            let cut: String = reason.chars().take(FAIL_REASON_MAX).collect();
            body.insert("failRsn".into(), json!(cut));
        }
        Value::Object(body)
    }
}

/// `UsageReporter` Protocol
pub trait UsageReporter: Send + Sync {
    fn record(&self, call: ExternalCall);
}

/// 통지 안 함 : 직접 만든 클라이언트의 기본값
pub struct NoUsageReporter;

impl UsageReporter for NoUsageReporter {
    fn record(&self, _call: ExternalCall) {}
}

pub fn no_usage() -> Arc<dyn UsageReporter> {
    Arc::new(NoUsageReporter)
}

pub struct JavaUsageReporter {
    backend: Backend,
    cookie: Option<HeaderValue>,
}

impl JavaUsageReporter {
    /// `get_usage_reporter` : 요청의 `Cookie` 헤더(첫 값) 그대로
    pub fn new(backend: Backend, cookie: Option<HeaderValue>) -> Self {
        Self { backend, cookie }
    }
}

impl UsageReporter for JavaUsageReporter {
    fn record(&self, call: ExternalCall) {
        // 쿠키 없는 호출(Java -> 서버 등)은 Java가 회원을 못 정해 보내지 않음
        let Some(cookie) = self.cookie.clone().filter(|c| !c.is_empty()) else {
            return;
        };
        if !self.backend.has_base_url() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let backend = self.backend.clone();
        runtime.spawn(send(backend, cookie, call));
    }
}

async fn send(backend: Backend, cookie: HeaderValue, call: ExternalCall) {
    let body = call.body();
    let code = call.api.code();
    let res = backend
        .request(Method::POST, PATH, TIMEOUT_SEC, |b| {
            b.header(header::COOKIE, cookie)
                .header("X-Requested-With", "XMLHttpRequest")
                .json(&body)
        })
        .await;
    match res {
        // `backend::reason` 끝 단어가 httpx 예외 이름(ConnectError·ReadTimeout 등)
        Err(reason) => {
            let name = reason.rsplit(' ').next().unwrap_or(&reason);
            logs::warning(LOGGER, format!("외부 API 사용량 통지 실패({name}): {code}"));
        }
        Ok(res) if !(200..300).contains(&res.status) => {
            logs::warning(
                LOGGER,
                format!("외부 API 사용량 통지 실패(Java {}): {code}", res.status),
            );
        }
        Ok(_) => {}
    }
}

pub fn elapsed_ms(started: Instant) -> u64 {
    (started.elapsed().as_secs_f64() * 1000.0).round().max(0.0) as u64
}

/// Python 참·거짓 : None·0·빈 값은 거짓
fn truthy_int(usage: &Value, key: &str) -> Option<i64> {
    usage.get(key).and_then(Value::as_i64).filter(|n| *n != 0)
}

/// 2026-11-24 사람 결정 : 입력 = input + 캐시 읽기 + 캐시 쓰기, 출력 = output
/// OpenAI 채팅은 prompt_tokens(캐시 포함)·completion_tokens, 이미지는 input·output_tokens
pub fn token_counts(usage: Option<&Value>) -> (Option<i64>, Option<i64>) {
    let Some(usage) = usage.filter(|u| !u.is_null()) else {
        return (None, None);
    };
    let total = truthy_int(usage, "input_tokens")
        .or_else(|| truthy_int(usage, "prompt_tokens"))
        .unwrap_or(0)
        + truthy_int(usage, "cache_read_input_tokens").unwrap_or(0)
        + truthy_int(usage, "cache_creation_input_tokens").unwrap_or(0);
    let output = match usage.get("output_tokens").filter(|v| !v.is_null()) {
        Some(value) => value.as_i64(),
        None => usage.get("completion_tokens").and_then(Value::as_i64),
    };
    (Some(total), output)
}

pub fn succeeded(api: ExternalApi, started: Instant, usage: Option<&Value>) -> ExternalCall {
    let (input_tokens, output_tokens) = token_counts(usage);
    ExternalCall {
        api,
        result: CallResult::Success,
        rspns_ms: elapsed_ms(started),
        http_status: Some(200),
        input_tokens,
        output_tokens,
        fail_reason: None,
    }
}

/// 응답은 왔지만 쓸 수 없는 호출(거절·모양 오류·오류 응답)
pub fn failed(
    api: ExternalApi,
    started: Instant,
    reason: &str,
    usage: Option<&Value>,
) -> ExternalCall {
    let (input_tokens, output_tokens) = token_counts(usage);
    ExternalCall {
        api,
        result: CallResult::Fail,
        rspns_ms: elapsed_ms(started),
        http_status: None,
        input_tokens,
        output_tokens,
        fail_reason: Some(reason.to_owned()),
    }
}

/// `errored`가 보는 예외 종류
#[derive(Clone, Copy, Debug)]
pub enum CallError<'a> {
    /// `APITimeoutError`
    Timeout,
    /// `APIStatusError`
    Status(u16),
    /// 그 밖의 `APIError`(`APIConnectionError` 등)
    Api,
    /// SDK 밖 예외 : `type(error).__name__`
    Other(&'a str),
}

/// 예외로 끝난 호출 -> 시간초과·실패 구분
pub fn errored(api: ExternalApi, started: Instant, error: CallError<'_>) -> ExternalCall {
    let rspns_ms = elapsed_ms(started);
    let (result, http_status, reason) = match error {
        CallError::Timeout => (CallResult::Timeout, None, "timeout".to_owned()),
        CallError::Status(status) => (
            CallResult::Fail,
            Some(status),
            format!("api_error {status}"),
        ),
        CallError::Api => (CallResult::Fail, None, "api_error".to_owned()),
        CallError::Other(name) => (CallResult::Fail, None, format!("network {name}")),
    };
    ExternalCall {
        api,
        result,
        rspns_ms,
        http_status,
        input_tokens: None,
        output_tokens: None,
        fail_reason: Some(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(result: CallResult) -> ExternalCall {
        ExternalCall {
            api: ExternalApi::Character,
            result,
            rspns_ms: 12,
            http_status: None,
            input_tokens: None,
            output_tokens: None,
            fail_reason: None,
        }
    }

    #[test]
    fn body_drops_empty_fields_in_order() {
        let body = call(CallResult::Success).body();
        assert_eq!(
            body.to_string(),
            r#"{"extlApiSeCd":"SYSC0017","callRsltCd":"SYSC0021","rspnsMs":12}"#
        );
        let full = ExternalCall {
            http_status: Some(500),
            input_tokens: Some(0),
            output_tokens: Some(3),
            fail_reason: Some("api_error 500".into()),
            ..call(CallResult::Fail)
        };
        assert_eq!(
            full.body().to_string(),
            r#"{"extlApiSeCd":"SYSC0017","callRsltCd":"SYSC0022","rspnsMs":12,"httpSttsVl":500,"inptTknCnt":0,"otptTknCnt":3,"failRsn":"api_error 500"}"#
        );
    }

    #[test]
    fn fail_reason_is_cut_by_characters_and_empty_is_dropped() {
        let long = ExternalCall {
            fail_reason: Some("가".repeat(FAIL_REASON_MAX + 5)),
            ..call(CallResult::Fail)
        };
        let body = long.body();
        assert_eq!(
            body["failRsn"].as_str().unwrap().chars().count(),
            FAIL_REASON_MAX
        );
        let empty = ExternalCall {
            fail_reason: Some(String::new()),
            ..call(CallResult::Fail)
        };
        assert!(empty.body().get("failRsn").is_none());
    }

    #[test]
    fn token_counts_follow_the_python_rules() {
        assert_eq!(token_counts(None), (None, None));
        assert_eq!(token_counts(Some(&Value::Null)), (None, None));
        let image = json!({"input_tokens": 300, "output_tokens": 50});
        assert_eq!(token_counts(Some(&image)), (Some(300), Some(50)));
        let chat = json!({"prompt_tokens": 100, "completion_tokens": 20});
        assert_eq!(token_counts(Some(&chat)), (Some(100), Some(20)));
        // input이 0이면 prompt로, 캐시 읽기·쓰기는 더함
        let mixed = json!({"input_tokens": 0, "prompt_tokens": 7, "cache_read_input_tokens": 2,
            "cache_creation_input_tokens": 1, "output_tokens": 0, "completion_tokens": 9});
        assert_eq!(token_counts(Some(&mixed)), (Some(10), Some(0)));
        // output_tokens가 null이면 completion_tokens, 둘 다 없으면 None
        let none = json!({"output_tokens": null});
        assert_eq!(token_counts(Some(&none)), (Some(0), None));
    }

    #[test]
    fn errored_splits_timeout_status_api_and_other() {
        let started = Instant::now();
        let api = ExternalApi::Character;
        let t = errored(api, started, CallError::Timeout);
        assert_eq!(
            (t.result, t.http_status, t.fail_reason.as_deref()),
            (CallResult::Timeout, None, Some("timeout"))
        );
        let s = errored(api, started, CallError::Status(429));
        assert_eq!(
            (s.result, s.http_status, s.fail_reason.as_deref()),
            (CallResult::Fail, Some(429), Some("api_error 429"))
        );
        let a = errored(api, started, CallError::Api);
        assert_eq!(
            (a.result, a.http_status, a.fail_reason.as_deref()),
            (CallResult::Fail, None, Some("api_error"))
        );
        let o = errored(api, started, CallError::Other("JSONDecodeError"));
        assert_eq!(o.fail_reason.as_deref(), Some("network JSONDecodeError"));
    }

    #[test]
    fn succeeded_and_failed_carry_status_and_tokens() {
        let started = Instant::now();
        let usage = json!({"prompt_tokens": 100, "completion_tokens": 20});
        let ok = succeeded(ExternalApi::Character, started, Some(&usage));
        assert_eq!(
            (ok.result, ok.http_status, ok.input_tokens, ok.output_tokens),
            (CallResult::Success, Some(200), Some(100), Some(20))
        );
        let bad = failed(
            ExternalApi::Character,
            started,
            "invalid_output",
            Some(&usage),
        );
        assert_eq!(
            (bad.result, bad.http_status, bad.fail_reason.as_deref()),
            (CallResult::Fail, None, Some("invalid_output"))
        );
    }

    #[test]
    fn java_reporter_without_cookie_or_address_sends_nothing() {
        // 런타임 밖이라 보낼 수 있으면 패닉 없이 그냥 돌아옴 : 조건만 확인
        JavaUsageReporter::new(Backend::new(""), Some(HeaderValue::from_static("a=1")))
            .record(call(CallResult::Success));
        JavaUsageReporter::new(Backend::new("http://127.0.0.1:9"), None)
            .record(call(CallResult::Success));
    }
}
