//! Durable external-request receipts. A lost response is never permission to resend.

use crate::{checkpoint::atomic_write, execution};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Control {
    pub intent: String,
    pub stopped_services: Vec<String>,
    /// IDs identify an exact previous attempt, so persistent authorization is consumed once.
    pub resend: Vec<String>,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            intent: "run".into(),
            stopped_services: vec![],
            resend: vec![],
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Sending,
    Completed,
    /// DNS or connection establishment failed before the request body could be sent.
    NotSent,
    Rejected,
    Failed,
    Uncertain,
    /// The logical unit was intentionally completed locally without a network call.
    Skipped,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Attempt {
    pub attempt: u32,
    pub state: State,
    pub request_id: String,
    #[serde(default)]
    pub http_status: Option<u16>,
    #[serde(default)]
    pub error_category: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Receipt {
    pub schema: u32,
    pub stable_id: String,
    /// Schema-2 name for stable_id. Kept separately so schema-1 receipts remain readable.
    #[serde(default)]
    pub logical_id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub segment_start: Option<f64>,
    #[serde(default)]
    pub segment_end: Option<f64>,
    #[serde(default)]
    pub provider_request_id: Option<String>,
    pub request_id: String,
    pub purpose: String,
    #[serde(default)]
    pub description: String,
    pub service_version: String,
    pub attempt: u32,
    pub state: State,
    pub http_status: Option<u16>,
    pub response: Option<Value>,
    pub message: Option<String>,
    /// A reviewed compatibility rejection.
    #[serde(default)]
    pub unsupported_response_format: bool,
    /// Explicit component reprocessing permits this exact known-failed attempt once.
    /// Sending/uncertain attempts still require Control::resend authorization.
    #[serde(default)]
    pub retry_authorized: Option<String>,
    /// Prior attempts are append-only; the top-level fields describe the latest attempt.
    #[serde(default)]
    pub attempts: Vec<Attempt>,
}

#[derive(Debug)]
pub struct Failure {
    pub status: Option<u16>,
    pub retryable: bool,
    pub uncertain: bool,
    pub message: String,
    pub unsupported_response_format: bool,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}
impl Failure {
    fn local(error: impl std::fmt::Display) -> Self {
        Self {
            status: None,
            retryable: false,
            uncertain: false,
            message: error.to_string(),
            unsupported_response_format: false,
        }
    }
}

fn content_policy_violation(value: Option<&Value>) -> bool {
    let Some(error) = value.and_then(|value| value.get("error")) else {
        return false;
    };
    ["type", "code"].into_iter().any(|field| {
        error
            .get(field)
            .and_then(Value::as_str)
            .map(|value| value.trim().replace([' ', '-'], "_").to_ascii_lowercase())
            .as_deref()
            == Some("content_policy_violation")
    })
}

fn rejection_message(status: u16, value: Option<&Value>, details: Option<&str>) -> String {
    let generic = if content_policy_violation(value) {
        "服务因内容策略拒绝了此请求，可尝试其他兼容的 AI 服务。 / The service rejected this request due to its content policy; another compatible AI service may accept it. [content_policy_violation]".into()
    } else {
        match status {
        401 => "服务未接受此任务保存的凭据，请检查对应服务的 API Key。 / The service rejected the saved credentials; check the API key for that service.".into(),
        403 => "此任务使用的凭据没有访问该服务或模型的权限。 / The credentials used by this task cannot access that service or model.".into(),
        404 => "服务未找到此任务指定的接口或模型，请检查服务地址和模型。 / The service does not have the endpoint or model this task names; check the base URL and model.".into(),
        429 => "服务请求次数达到限制，请稍后重试。 / The service rate limit was reached; try again later.".into(),
        400 | 422 => {
            format!("服务拒绝了请求参数（HTTP {status}），请检查此任务使用的模型与服务设置。 / The service rejected the request parameters (HTTP {status}); check the model and service settings for this task.")
        }
            _ => format!("服务未完成此请求（HTTP {status}）。 / The service did not complete this request (HTTP {status})."),
        }
    };
    match details {
        Some(details) if !details.is_empty() => format!("{generic} [{details}]"),
        _ => generic,
    }
}

/// Temporary diagnostics: preserve the complete provider response so parameter
/// rejections can be diagnosed from the task log. Known credential-like markers
/// are still redacted before the body is persisted.
fn provider_error_details(
    value: Option<&Value>,
    provider_request_id: Option<&str>,
) -> Option<String> {
    let mut details = Vec::new();
    if let Some(request_id) = provider_request_id {
        details.push(format!("provider_request_id={request_id}"));
    }
    if let Some(mut value) = value.cloned() {
        sanitize_provider_value(&mut value);
        if let Ok(body) = serde_json::to_string(&value)
            && !body.is_empty()
        {
            details.push(format!("provider_response={body}"));
        }
    }
    (!details.is_empty()).then(|| details.join(", "))
}

fn sanitize_provider_value(value: &mut Value) {
    match value {
        Value::String(text) => {
            let mut sanitized = text.trim().replace(['\r', '\n'], " ");
            for marker in [
                "data:audio/",
                "Bearer ",
                "api_key=",
                "apikey=",
                "access_token=",
            ] {
                if let Some(index) = sanitized.find(marker) {
                    sanitized.truncate(index);
                    sanitized.push_str("[已隐藏敏感内容]");
                }
            }
            *text = sanitized;
        }
        Value::Array(values) => values.iter_mut().for_each(sanitize_provider_value),
        Value::Object(values) => {
            for (key, value) in values {
                if matches!(
                    key.to_ascii_lowercase().as_str(),
                    "authorization" | "api_key" | "apikey" | "access_token" | "token"
                ) {
                    *value = Value::String("[已隐藏敏感内容]".into());
                } else {
                    sanitize_provider_value(value);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// A status alone is not evidence that changing the payload will help. Classify
/// only an explicit rejection of response_format, without retaining error text.
fn rejects_response_format(status: u16, value: Option<&Value>) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let Some(error) = value.and_then(|v| v.get("error")) else {
        return false;
    };
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let param = error
        .get("param")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let named = param == "response_format" || message.contains("response_format");
    named
        && (matches!(
            code,
            "unsupported_parameter" | "unknown_parameter" | "unrecognized_parameter"
        ) || [
            "not supported",
            "unsupported",
            "unknown parameter",
            "unrecognized",
            "not recognized",
            "does not support",
            "不支持",
        ]
        .iter()
        .any(|term| message.contains(term)))
}

pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
    pub provider_request_id: Option<String>,
}
pub struct NetworkFailure {
    pub message: String,
    pub definitely_unsent: bool,
}

struct Ledger {
    diagnostics: Option<crate::diagnostics::Journal>,
    dir: PathBuf,
    control_path: Option<PathBuf>,
    service_versions: BTreeMap<String, String>,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    emitted: Mutex<HashSet<String>>,
}
static ACTIVE: OnceLock<Mutex<Option<Arc<Ledger>>>> = OnceLock::new();
fn active() -> Option<Arc<Ledger>> {
    ACTIVE.get_or_init(|| Mutex::new(None)).lock().ok()?.clone()
}
pub fn is_active() -> bool {
    active().is_some()
}

pub(crate) fn record_diagnostic(event: Value) {
    if let Some(ledger) = active() {
        ledger.record(event);
    }
}

pub(crate) fn record_request_diagnostic(
    service: &str,
    purpose: &str,
    endpoint: &str,
    payload: &Value,
    mut event: Value,
) {
    if let Some(ledger) = active()
        && let Ok((id, _)) = ledger.identity(service, purpose, endpoint, payload)
    {
        event["stable_id"] = id.into();
        event["purpose"] = purpose.into();
        ledger.record(event);
    }
}
pub struct Guard(Arc<Ledger>);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.record(serde_json::json!({"type":"round_closed"}));
        // 锁中毒也要清掉当前 guard：否则 install 会一直报「同一进程不能同时执行两个任务」
        let mut current = ACTIVE
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if current
            .as_ref()
            .is_some_and(|value| Arc::ptr_eq(value, &self.0))
        {
            *current = None;
        }
    }
}

pub fn install(
    work_dir: &Path,
    control_path: Option<&Path>,
    service_versions: &BTreeMap<String, String>,
) -> Result<Guard> {
    let ledger = Arc::new(Ledger::new(work_dir, control_path, service_versions)?);
    let mut current = ACTIVE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| {
            anyhow::anyhow!("任务请求状态锁不可用 / Task request ledger lock unavailable")
        })?;
    anyhow::ensure!(
        current.is_none(),
        "同一进程不能同时执行两个任务 / Another task is already active"
    );
    *current = Some(ledger.clone());
    Ok(Guard(ledger))
}

/// Safe boundaries for local work. Unknown cloud receipts do not prevent saving local work.
pub fn check_control() -> Result<()> {
    if let Some(ledger) = active() {
        ledger.check_intent(None).map_err(anyhow::Error::new)?;
    }
    Ok(())
}

/// 轮询任务控制文件，意图不再是 run 时返回 Err。配合 `tokio::select!` 打断
/// 长时间运行的分支（子进程句谋 kill_on_drop 随分支 dropped 生效）。
/// 无活动任务账本时 check_control 恒 Ok，此 future 永不完成，不影响 CLI 独立调用。
pub async fn watch_control() -> anyhow::Error {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if let Err(e) = check_control() {
            return e;
        }
    }
}

/// Exposes unresolved attempts for task state reconciliation even if the process crashed.
pub fn receipts(work_dir: &Path) -> Result<Vec<Receipt>> {
    read_receipts(&work_dir.join("requests"))
}
fn read_receipts(dir: &Path) -> Result<Vec<Receipt>> {
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let mut result = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "json") {
            let mut receipt: Receipt = serde_json::from_slice(&std::fs::read(path)?).context("外部请求记录损坏；没有重新发送 / Request receipt is damaged; no request was resent")?;
            if receipt.logical_id.is_empty() {
                receipt.logical_id = receipt.stable_id.clone();
            }
            if receipt.stage.is_empty() {
                receipt.stage = receipt.purpose.clone();
            }
            result.push(receipt);
        }
    }
    Ok(result)
}

impl Ledger {
    fn identity(
        &self,
        service: &str,
        purpose: &str,
        endpoint: &str,
        payload: &Value,
    ) -> Result<(String, String)> {
        let version = self
            .service_versions
            .get(service)
            .cloned()
            .unwrap_or_else(|| format!("snapshot:{}", execution::digest(endpoint.as_bytes())));
        let id = execution::digest(&serde_json::to_vec(
            &serde_json::json!({"service_version":version,"purpose":purpose,"endpoint":endpoint,"payload":payload}),
        )?);
        // Older translation receipts used the proofreading service binding. Keep their
        // identity so upgrading cannot resend a completed or uncertain request.
        if service == "translation" && !self.dir.join(format!("{id}.json")).exists() {
            let (legacy, legacy_version) = self.identity("llm", purpose, endpoint, payload)?;
            if self.dir.join(format!("{legacy}.json")).exists() {
                return Ok((legacy, legacy_version));
            }
        }
        Ok((id, version))
    }
    fn new(
        work_dir: &Path,
        control_path: Option<&Path>,
        versions: &BTreeMap<String, String>,
    ) -> Result<Self> {
        let dir = work_dir.join("requests");
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            diagnostics: match crate::diagnostics::Journal::new(work_dir) {
                Ok(journal) => Some(journal),
                Err(_) => {
                    tracing::warn!(
                        "AI diagnostic log could not be created; task processing continues"
                    );
                    None
                }
            },
            dir,
            control_path: control_path.map(Path::to_path_buf),
            service_versions: versions.clone(),
            locks: Mutex::new(HashMap::new()),
            emitted: Mutex::new(HashSet::new()),
        })
    }
    fn control(&self) -> Result<Control> {
        match &self.control_path {
            Some(path) if path.exists() => serde_json::from_slice(&std::fs::read(path)?)
                .context("任务控制状态无法读取；已停止派发 / Cannot read task control"),
            _ => Ok(Control::default()),
        }
    }
    fn block(&self, reason: &str, request: Option<&Receipt>, message: &str) -> Failure {
        self.record(serde_json::json!({"type":"blocked", "reason":reason,
            "request_id":request.map(|r| &r.request_id)}));
        let request_id = request.map(|r| r.request_id.clone());
        let message = request.filter(|r| !r.description.is_empty()).map_or_else(
            || message.to_string(),
            |r| format!("{}：{message}", r.description),
        );
        let signature = format!("{reason}:{request_id:?}:{message}");
        if self
            .emitted
            .lock()
            .map(|mut seen| seen.insert(signature))
            .unwrap_or(true)
        {
            crate::progress::emit(
                serde_json::json!({"type":"blocked","reason":reason,"request_id":request_id,"purpose":request.map(|r|&r.purpose),"message":message,"description":request.map(|r|&r.description)}),
            );
        }
        Failure {
            status: None,
            retryable: false,
            uncertain: reason == "uncertain",
            message,
            unsupported_response_format: false,
        }
    }
    fn check_intent(&self, service_version: Option<&str>) -> std::result::Result<Control, Failure> {
        let control = self.control().map_err(Failure::local)?;
        let reason = match control.intent.as_str() {
            "run" => None,
            "pause" => Some((
                "paused",
                "生成已暂停，进度已保留 / Generation paused; progress retained",
            )),
            "cancel" => Some((
                "cancelled",
                "任务已取消，已有成果已保留 / Task cancelled; saved results retained",
            )),
            "quit" => Some((
                "quit",
                "已保存进度，等待下次继续 / Progress saved; waiting to continue",
            )),
            _ => Some((
                "paused",
                "任务运行意图无效，已停止派发 / Invalid task intent; dispatch stopped",
            )),
        };
        if let Some((reason, message)) = reason {
            return Err(self.block(reason, None, message));
        }
        if service_version
            .is_some_and(|version| control.stopped_services.iter().any(|v| v == version))
        {
            return Err(self.block(
                "service_stopped",
                None,
                "此服务已删除，没有发送新请求 / Service deleted; no new request sent",
            ));
        }
        Ok(control)
    }
    fn save(&self, receipt: &Receipt) -> std::result::Result<(), Failure> {
        let mut persisted = receipt.clone();
        if let Some(attempt) = persisted
            .attempts
            .iter_mut()
            .find(|attempt| attempt.request_id == receipt.request_id)
        {
            attempt.state = receipt.state.clone();
            attempt.http_status = receipt.http_status;
            attempt.error_category = receipt.message.as_ref().map(|_| match &receipt.state {
                State::Uncertain => "incomplete_response".into(),
                State::Failed => "failed".into(),
                State::Rejected => "rejected".into(),
                State::Skipped => "skipped".into(),
                _ => "completed".into(),
            });
        } else {
            persisted.attempts.push(Attempt {
                attempt: receipt.attempt,
                state: receipt.state.clone(),
                request_id: receipt.request_id.clone(),
                http_status: receipt.http_status,
                error_category: None,
                started_at: None,
                finished_at: None,
            });
        }
        atomic_write(
            &self.dir.join(format!("{}.json", receipt.stable_id)),
            &serde_json::to_vec_pretty(&persisted).map_err(Failure::local)?,
        )
        .map_err(Failure::local)?;
        self.record(
            serde_json::json!({"type":"receipt", "stable_id":receipt.stable_id,
            "request_id":receipt.request_id, "purpose":receipt.purpose,
            "attempt":receipt.attempt, "state":receipt.state, "http_status":receipt.http_status,
            "provider_request_id":receipt.provider_request_id,
            "segment_start":receipt.segment_start, "segment_end":receipt.segment_end,
            "message":receipt.message}),
        );
        Ok(())
    }

    fn record(&self, event: Value) {
        if let Some(journal) = &self.diagnostics {
            journal.record(event);
        }
    }
    #[cfg(test)]
    fn send(
        &self,
        service: &str,
        purpose: &str,
        endpoint: &str,
        identity: &Value,
        send: impl FnOnce() -> std::result::Result<HttpResponse, NetworkFailure>,
        validate: impl FnOnce(&Value) -> Result<()>,
    ) -> std::result::Result<Value, Failure> {
        self.send_described(
            service, purpose, purpose, endpoint, identity, send, validate,
        )
    }
    // Keep the transport, validation and persisted request identity explicit at the call site.
    #[allow(clippy::too_many_arguments)]
    fn send_described(
        &self,
        service: &str,
        purpose: &str,
        description: &str,
        endpoint: &str,
        identity: &Value,
        send: impl FnOnce() -> std::result::Result<HttpResponse, NetworkFailure>,
        validate: impl FnOnce(&Value) -> Result<()>,
    ) -> std::result::Result<Value, Failure> {
        let (stable_id, service_version) = self
            .identity(service, purpose, endpoint, identity)
            .map_err(Failure::local)?;
        let lock = self
            .locks
            .lock()
            .map_err(Failure::local)?
            .entry(stable_id.clone())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone();
        let _lock = lock.lock().map_err(Failure::local)?;
        let path = self.dir.join(format!("{stable_id}.json"));
        let old: Option<Receipt> = if path.exists() {
            Some(
                serde_json::from_slice(&std::fs::read(&path).map_err(Failure::local)?)
                    .map_err(Failure::local)?,
            )
        } else {
            None
        };
        if let Some(old) = &old
            && old.state == State::Completed
        {
            let response = old.response.clone().ok_or_else(|| {
                Failure::local(
                    "已完成请求缺少保存结果；没有重新发送 / Saved request result is missing",
                )
            })?;
            validate(&response).map_err(Failure::local)?;
            return Ok(response);
        }
        let control = self.check_intent(Some(&service_version))?;
        let authorized = old.as_ref().is_some_and(|receipt| {
            control.resend.contains(&receipt.request_id)
                || (matches!(receipt.state, State::Failed | State::Rejected)
                    && receipt.retry_authorized.as_ref() == Some(&receipt.request_id))
        });
        if let Some(old) = &old {
            if matches!(old.state, State::Sending | State::Uncertain)
                && !authorized
                && !(old.state == State::Uncertain && old.attempt == 1)
            {
                let mut uncertain = old.clone();
                uncertain.state = State::Uncertain;
                self.save(&uncertain)?;
                return Err(self.block("uncertain", Some(old), "未收到服务的确定结果。服务可能已处理这部分，再次提交可能产生额外费用 / Service result is uncertain; resending may incur additional charges"));
            }
            if old.state == State::Failed
                && !authorized
                && !old.http_status.is_some_and(|status| status >= 500)
            {
                return Err(Failure {
                    status: old.http_status,
                    retryable: false,
                    uncertain: false,
                    message: old.message.clone().unwrap_or_else(|| {
                        "此请求未完成，已保留响应 / Request failed; response retained".into()
                    }),
                    unsupported_response_format: old.unsupported_response_format,
                });
            }
            if old.state == State::Rejected && old.http_status != Some(429) && !authorized {
                return Err(Failure {
                    status: old.http_status,
                    retryable: false,
                    uncertain: false,
                    message: old.message.clone().unwrap_or_else(|| {
                        "服务拒绝了此请求 / Service rejected this request".into()
                    }),
                    unsupported_response_format: old.unsupported_response_format,
                });
            }
        }
        // Unknown results belong to one logical unit. Pipeline dependency checks decide
        // whether a downstream stage may start; unrelated units must keep running.
        let attempt = old.as_ref().map_or(1, |r| r.attempt + 1);
        let mut receipt = Receipt {
            schema: 2,
            stable_id: stable_id.clone(),
            logical_id: stable_id.clone(),
            task_id: String::new(),
            stage: purpose.into(),
            segment_start: identity.get("segment_start").and_then(Value::as_f64),
            segment_end: identity.get("segment_end").and_then(Value::as_f64),
            provider_request_id: None,
            request_id: format!("{stable_id}.{attempt}"),
            purpose: purpose.into(),
            description: description.into(),
            service_version,
            attempt,
            state: State::Sending,
            http_status: None,
            response: None,
            message: None,
            unsupported_response_format: false,
            retry_authorized: None,
            attempts: old
                .as_ref()
                .map_or_else(Vec::new, |previous| previous.attempts.clone()),
        };
        // This durable write happens before the only call that can send network bytes.
        self.save(&receipt)?;
        let response = match send() {
            Ok(response) => response,
            Err(error) => {
                if error.definitely_unsent {
                    receipt.state = State::NotSent;
                    receipt.message = Some(error.message.clone());
                    self.save(&receipt)?;
                    return Err(Failure {
                        status: None,
                        retryable: true,
                        uncertain: false,
                        message: error.message,
                        unsupported_response_format: false,
                    });
                }
                receipt.state = State::Uncertain;
                receipt.message = Some(error.message);
                self.save(&receipt)?;
                let mut failure = self.block(
                    "uncertain",
                    Some(&receipt),
                    "未收到服务的确定结果。服务可能已处理这部分；将自动重试一次 / Service result is uncertain; one automatic retry will be attempted",
                );
                // A single bounded retry recovers transient response loss. A second
                // uncertain attempt remains manual-only to avoid an unbounded duplicate.
                failure.retryable = matches!(
                    crate::ai_state::retry_decision(
                        crate::ai_state::AttemptState::Uncertain,
                        receipt.attempt,
                        false,
                    ),
                    crate::ai_state::RetryDecision::Automatic
                );
                return Err(failure);
            }
        };
        receipt.provider_request_id = response.provider_request_id.clone();
        receipt.http_status = Some(response.status);
        let value = serde_json::from_slice::<Value>(&response.body);
        if response.status == 429 || (400..500).contains(&response.status) {
            receipt.state = State::Rejected;
            receipt.unsupported_response_format =
                rejects_response_format(response.status, value.as_ref().ok());
            receipt.message = Some(rejection_message(
                response.status,
                value.as_ref().ok(),
                provider_error_details(
                    value.as_ref().ok(),
                    response.provider_request_id.as_deref(),
                )
                .as_deref(),
            ));
            self.save(&receipt)?;
            return Err(Failure {
                status: Some(response.status),
                // Each caller bounds its retry loop; a later task continuation may retry
                // a confirmed rejection without requiring uncertain-request authorization.
                retryable: response.status == 429,
                uncertain: false,
                message: receipt.message.unwrap(),
                unsupported_response_format: receipt.unsupported_response_format,
            });
        }
        if !(200..300).contains(&response.status) {
            if response.status >= 500 {
                receipt.state = State::Failed;
                receipt.message = Some(rejection_message(
                    response.status,
                    value.as_ref().ok(),
                    provider_error_details(
                        value.as_ref().ok(),
                        response.provider_request_id.as_deref(),
                    )
                    .as_deref(),
                ));
                self.save(&receipt)?;
                return Err(Failure {
                    status: Some(response.status),
                    retryable: true,
                    uncertain: false,
                    message: receipt.message.unwrap(),
                    unsupported_response_format: false,
                });
            }
            receipt.state = State::Uncertain;
            self.save(&receipt)?;
            return Err(self.block("uncertain", Some(&receipt), "服务返回错误，无法确认是否已处理。再次提交可能产生额外费用 / Service processing is uncertain"));
        }
        let value = match value {
            Ok(value) => value,
            Err(_) => {
                receipt.state = State::Failed;
                receipt.message = Some(
                    "服务已回应，但返回的内容不是有效 JSON / Service returned invalid JSON".into(),
                );
                self.save(&receipt)?;
                return Err(Failure::local(receipt.message.unwrap()));
            }
        };
        if let Err(error) = validate(&value) {
            receipt.state = State::Failed;
            receipt.message = Some(format!("{error:#}"));
            self.save(&receipt)?;
            return Err(Failure::local(receipt.message.unwrap()));
        }
        receipt.state = State::Completed;
        receipt.response = Some(value.clone());
        self.save(&receipt)?;
        Ok(value)
    }
}

/// Persist batching policy before sending requests; preserve legacy receipt identities.
pub(crate) fn cross_section_batches(purpose: &str) -> Result<bool> {
    batching_policy(purpose, "cross-section-v1")
}

/// Batches bounded by text length; tasks that already sent requests keep their
/// earlier batches so completed responses are still reused.
pub(crate) fn char_limited_batches(purpose: &str) -> Result<bool> {
    batching_policy(purpose, "char-limit-v1")
}

fn batching_policy(purpose: &str, policy: &str) -> Result<bool> {
    let Some(ledger) = active() else {
        return Ok(true);
    };
    let marker = ledger.dir.join(format!("{purpose}.{policy}"));
    if marker.exists() {
        anyhow::ensure!(
            std::fs::read(&marker)? == b"1",
            "Invalid request batching checkpoint"
        );
        return Ok(true);
    }
    // Keep old request bodies stable, including completed and uncertain receipts.
    if read_receipts(&ledger.dir)?
        .iter()
        .any(|receipt| receipt.purpose == purpose)
    {
        return Ok(false);
    }
    crate::checkpoint::atomic_write(&marker, b"1")?;
    Ok(true)
}

/// Read-only recovery probe; never authorizes or sends a request.
pub(crate) fn cached_response(
    service: &str,
    purpose: &str,
    endpoint: &str,
    payload: &Value,
) -> Result<Option<Value>> {
    let Some(ledger) = active() else {
        return Ok(None);
    };
    let (id, _) = ledger.identity(service, purpose, endpoint, payload)?;
    let path = ledger.dir.join(format!("{id}.json"));
    if !path.exists() {
        return Ok(None);
    }
    let receipt: Receipt = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok((receipt.state == State::Completed)
        .then_some(receipt.response)
        .flatten())
}

pub fn json_request(
    service: &str,
    purpose: &str,
    endpoint: &str,
    identity: &Value,
    send: impl FnOnce() -> std::result::Result<HttpResponse, NetworkFailure>,
    validate: impl FnOnce(&Value) -> Result<()>,
) -> std::result::Result<Value, Failure> {
    json_request_described(
        service, purpose, purpose, endpoint, identity, send, validate,
    )
}

pub fn json_request_described(
    service: &str,
    purpose: &str,
    description: &str,
    endpoint: &str,
    identity: &Value,
    send: impl FnOnce() -> std::result::Result<HttpResponse, NetworkFailure>,
    validate: impl FnOnce(&Value) -> Result<()>,
) -> std::result::Result<Value, Failure> {
    if let Some(ledger) = active() {
        return ledger.send_described(
            service,
            purpose,
            description,
            endpoint,
            identity,
            send,
            validate,
        );
    }
    // The CLI has no durable task context. Only confirmed unsent/429/5xx are retryable.
    let response = send().map_err(|e| Failure {
        status: None,
        retryable: e.definitely_unsent,
        uncertain: !e.definitely_unsent,
        message: e.message,
        unsupported_response_format: false,
    })?;
    if !(200..300).contains(&response.status) {
        let value = serde_json::from_slice::<Value>(&response.body).ok();
        return Err(Failure {
            status: Some(response.status),
            retryable: response.status == 429 || response.status >= 500,
            uncertain: false,
            message: rejection_message(
                response.status,
                value.as_ref(),
                provider_error_details(value.as_ref(), response.provider_request_id.as_deref())
                    .as_deref(),
            ),
            unsupported_response_format: rejects_response_format(response.status, value.as_ref()),
        });
    }
    let value = serde_json::from_slice(&response.body).map_err(Failure::local)?;
    validate(&value).map_err(Failure::local)?;
    Ok(value)
}

/// Drain the HTTP body before recording completion; a body read error is still uncertain.
/// Cloud callers must disable redirects: a failed connection after a redirect would not
/// prove that the initial request was never handled.
pub fn receive(
    result: std::result::Result<ureq::Response, ureq::Error>,
) -> std::result::Result<HttpResponse, NetworkFailure> {
    use std::io::Read;
    let response = match result {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(error)) => {
            let definitely_unsent = matches!(
                error.kind(),
                ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed
            );
            return Err(NetworkFailure {
                message: if definitely_unsent {
                    "无法连接服务，尚未提交内容 / Could not connect; request content was not submitted"
                } else {
                    "未完整收到服务响应 / Did not receive a complete service response"
                }
                .into(),
                definitely_unsent,
            });
        }
    };
    let status = response.status();
    let request_id_headers = [
        "x-request-id",
        "x-dashscope-request-id",
        "request-id",
        "x-amzn-requestid",
        "x-ms-request-id",
        "trace-id",
        "x-trace-id",
    ];
    let provider_request_id = response
        .headers_names()
        .into_iter()
        .find(|name| {
            request_id_headers
                .iter()
                .any(|candidate| name.eq_ignore_ascii_case(candidate))
        })
        .and_then(|name| response.header(&name))
        .map(|value| {
            value
                .trim()
                .chars()
                .filter(|character| !character.is_control())
                .take(256)
                .collect::<String>()
        })
        .filter(|value| !value.is_empty());
    let mut body = Vec::new();
    response
        .into_reader()
        .take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut body)
        .map_err(|_| NetworkFailure {
            message: "服务响应接收中断 / Service response was interrupted".into(),
            definitely_unsent: false,
        })?;
    if body.len() > 32 * 1024 * 1024 {
        return Err(NetworkFailure {
            message: "服务响应超过接收上限 / Service response exceeds the receiving limit".into(),
            definitely_unsent: false,
        });
    }
    Ok(HttpResponse {
        status,
        body,
        provider_request_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn response_format_fallback_requires_explicit_provider_evidence() {
        for status in [400, 422] {
            assert!(rejects_response_format(
                status,
                Some(
                    &serde_json::json!({"error":{"param":"response_format","code":"unsupported_parameter"}})
                )
            ));
            assert!(rejects_response_format(
                status,
                Some(
                    &serde_json::json!({"error":{"message":"This model does not support response_format"}})
                )
            ));
            for error in [
                serde_json::json!({"error":{"message":"Invalid request parameters"}}),
                serde_json::json!({"error":{"param":"model","code":"unsupported_parameter"}}),
                serde_json::json!({"error":{"param":"response_format","message":"Request quota exhausted"}}),
            ] {
                assert!(!rejects_response_format(status, Some(&error)));
            }
        }
        assert!(!rejects_response_format(
            500,
            Some(&serde_json::json!({"error":{"message":"response_format is unsupported"}}))
        ));
    }

    #[test]
    fn content_policy_rejection_is_not_reported_as_a_credential_failure() {
        let policy = serde_json::json!({
            "error": {
                "message": "input rejected",
                "type": "content policy violation"
            }
        });
        let message = rejection_message(403, Some(&policy), None);
        assert!(message.contains("content_policy_violation"));
        assert!(message.contains("内容策略"));
        assert!(!message.contains("凭据没有访问"));

        let ordinary = rejection_message(403, Some(&serde_json::json!({})), None);
        assert!(ordinary.contains("凭据没有访问"));
        assert!(!ordinary.contains("content_policy_violation"));
    }

    #[test]
    fn provider_error_details_preserve_full_body_with_redaction() {
        let value = serde_json::json!({
            "request_id": "req-123",
            "code": "InvalidParameter",
            "message": "bad audio\nBearer secret data:audio/wav;base64,AAAA",
            "input": {"audio": "data:audio/wav;base64,AAAA"}
        });
        let details = provider_error_details(Some(&value), Some("dashscope-456")).unwrap();
        assert!(details.contains("provider_response="));
        assert!(details.contains("provider_request_id=dashscope-456"));
        assert!(details.contains("request_id"));
        assert!(details.contains("InvalidParameter"));
        assert!(details.contains("bad audio"));
        assert!(!details.contains("secret"));
        assert!(!details.contains("data:audio/"));

        let nested = serde_json::json!({"error": {"code": "invalid", "message": "no model"}});
        let details = provider_error_details(Some(&nested), None).unwrap();
        assert!(details.contains("\"error\""));
        assert!(details.contains("no model"));
    }

    #[test]
    fn transcription_receipt_keeps_segment_and_provider_request_id() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            assert!(stream.read(&mut request).unwrap() > 0);
            stream
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\nX-DashScope-Request-Id: provider-123\r\nConnection: close\r\n\r\n{}",
                )
                .unwrap();
        });
        let response = receive(ureq::get(&endpoint).call());
        server.join().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new(dir.path(), None, &Default::default()).unwrap();
        let identity = serde_json::json!({
            "audio_sha256":"audio-hash", "segment_start":464.125,
            "segment_end":464.75, "cut_start":463.875, "cut_end":465.0,
        });
        assert!(
            ledger
                .send(
                    "asr",
                    "transcription",
                    &endpoint,
                    &identity,
                    || response,
                    |_| Ok(()),
                )
                .is_err()
        );
        let receipt = receipts(dir.path()).unwrap().remove(0);
        assert_eq!(receipt.segment_start, Some(464.125));
        assert_eq!(receipt.segment_end, Some(464.75));
        assert_eq!(receipt.provider_request_id.as_deref(), Some("provider-123"));
        assert!(
            receipt
                .message
                .as_deref()
                .unwrap()
                .contains("provider_request_id=provider-123, provider_response={}")
        );
    }

    #[test]
    fn explicit_failed_component_authorization_is_consumed_before_sending() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new(dir.path(), None, &Default::default()).unwrap();
        let payload = serde_json::json!({"text":"lesson"});
        let calls = AtomicUsize::new(0);
        let reject = || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(HttpResponse {
                status: 400,
                body: br#"{"error":{"message":"invalid model"}}"#.to_vec(),
                provider_request_id: None,
            })
        };
        assert!(
            ledger
                .send(
                    "llm",
                    "summary",
                    "http://example.test",
                    &payload,
                    reject,
                    |_| Ok(())
                )
                .is_err()
        );
        let mut receipt = receipts(dir.path()).unwrap().remove(0);
        receipt.retry_authorized = Some(receipt.request_id.clone());
        ledger.save(&receipt).unwrap();
        assert!(
            ledger
                .send(
                    "llm",
                    "summary",
                    "http://example.test",
                    &payload,
                    reject,
                    |_| Ok(())
                )
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let mut receipt = receipts(dir.path()).unwrap().remove(0);
        assert!(receipt.retry_authorized.is_none());
        assert!(
            ledger
                .send(
                    "llm",
                    "summary",
                    "http://example.test",
                    &payload,
                    || panic!("same task may not repeat a rejected attempt"),
                    |_| Ok(())
                )
                .is_err()
        );
        // Even a stale/forged known-failure authorization never authorizes an unknown result.
        receipt.state = State::Uncertain;
        receipt.retry_authorized = Some(receipt.request_id.clone());
        ledger.save(&receipt).unwrap();
        assert!(
            ledger
                .send(
                    "llm",
                    "summary",
                    "http://example.test",
                    &payload,
                    || panic!("unknown requires Control::resend"),
                    |_| Ok(())
                )
                .unwrap_err()
                .uncertain
        );
    }
    fn success() -> std::result::Result<HttpResponse, NetworkFailure> {
        Ok(HttpResponse {
            status: 200,
            body: br#"{"text":"saved"}"#.to_vec(),
            provider_request_id: None,
        })
    }
    #[test]
    fn confirmed_connection_failure_can_resume_without_resend_authorization() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new(dir.path(), None, &Default::default()).unwrap();
        let payload = serde_json::json!({"text":"lesson"});
        let client = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(std::time::Duration::from_secs(2))
            .build();
        let failure = ledger
            .send(
                "llm",
                "summary",
                &endpoint,
                &payload,
                || receive(client.post(&endpoint).send_json(&payload)),
                |_| Ok(()),
            )
            .unwrap_err();
        assert!(failure.retryable);
        assert!(!failure.uncertain);
        assert_eq!(receipts(dir.path()).unwrap()[0].state, State::NotSent);
        ledger
            .send("llm", "summary", &endpoint, &payload, success, |_| Ok(()))
            .unwrap();
        let receipt = &receipts(dir.path()).unwrap()[0];
        assert_eq!(receipt.state, State::Completed);
        assert_eq!(receipt.attempt, 2);
    }

    #[test]
    fn confirmed_server_error_can_retry_without_manual_authorization() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new(dir.path(), None, &Default::default()).unwrap();
        let payload = serde_json::json!({"audio":"hash"});
        let failure = ledger
            .send(
                "asr",
                "transcription",
                "https://example.test",
                &payload,
                || {
                    Ok(HttpResponse {
                        status: 503,
                        body: br#"{"message":"busy"}"#.to_vec(),
                        provider_request_id: None,
                    })
                },
                |_| Ok(()),
            )
            .unwrap_err();
        assert!(failure.retryable);
        ledger
            .send(
                "asr",
                "transcription",
                "https://example.test",
                &payload,
                success,
                |_| Ok(()),
            )
            .unwrap();
        let receipt = &receipts(dir.path()).unwrap()[0];
        assert_eq!(receipt.state, State::Completed);
        assert_eq!(receipt.attempt, 2);
    }
    #[test]
    fn uncertain_attempt_requires_exact_single_use_authorization() {
        let dir = tempfile::tempdir().unwrap();
        let control = dir.path().join("control.json");
        let ledger = Ledger::new(dir.path(), Some(&control), &Default::default()).unwrap();
        let payload = serde_json::json!({"model":"test","audio":"hash"});
        let calls = AtomicUsize::new(0);
        let fail = || {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(NetworkFailure {
                message: "lost".into(),
                definitely_unsent: false,
            })
        };
        assert!(
            ledger
                .send(
                    "asr",
                    "transcription",
                    "https://example.test",
                    &payload,
                    fail,
                    |_| Ok(())
                )
                .unwrap_err()
                .uncertain
        );
        let first = receipts(dir.path()).unwrap()[0].request_id.clone();
        assert!(
            ledger
                .send(
                    "asr",
                    "transcription",
                    "https://example.test",
                    &payload,
                    fail,
                    |_| Ok(())
                )
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(
            ledger
                .send(
                    "asr",
                    "transcription",
                    "https://example.test",
                    &payload,
                    || panic!("third uncertain attempt must be manual-only"),
                    |_| Ok(())
                )
                .unwrap_err()
                .uncertain
        );
        atomic_write(
            &control,
            &serde_json::to_vec(&Control {
                resend: vec![first],
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
        assert!(
            ledger
                .send(
                    "asr",
                    "transcription",
                    "https://example.test",
                    &payload,
                    fail,
                    |_| Ok(())
                )
                .is_err()
        );
        assert!(
            ledger
                .send(
                    "asr",
                    "transcription",
                    "https://example.test",
                    &payload,
                    fail,
                    |_| Ok(())
                )
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let second = receipts(dir.path()).unwrap()[0].request_id.clone();
        atomic_write(
            &control,
            &serde_json::to_vec(&Control {
                resend: vec![second],
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
        let result = ledger
            .send(
                "asr",
                "transcription",
                "https://example.test",
                &payload,
                success,
                |_| Ok(()),
            )
            .unwrap();
        let cached = ledger
            .send(
                "asr",
                "transcription",
                "https://example.test",
                &payload,
                || panic!("completed request must not send again"),
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(cached, result);
    }
    #[test]
    fn durable_sending_and_protocol_failure_are_not_automatic_retries() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new(dir.path(), None, &Default::default()).unwrap();
        let payload = serde_json::json!({"text":"lesson"});
        let result = ledger.send(
            "llm",
            "proofreading",
            "https://example.test",
            &payload,
            || {
                assert_eq!(receipts(dir.path()).unwrap()[0].state, State::Sending);
                Ok(HttpResponse {
                    status: 200,
                    body: br#"{"error":"invalid"}"#.to_vec(),
                    provider_request_id: None,
                })
            },
            |_| anyhow::bail!("协议错误"),
        );
        assert!(result.is_err());
        assert!(
            ledger
                .send(
                    "llm",
                    "proofreading",
                    "https://example.test",
                    &payload,
                    || panic!("protocol errors must not resend"),
                    |_| Ok(())
                )
                .is_err()
        );
    }
    #[test]
    fn paused_or_revoked_service_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.json");
        let versions = BTreeMap::from([("llm".into(), "service-v1".into())]);
        let ledger = Ledger::new(dir.path(), Some(&path), &versions).unwrap();
        for control in [
            Control {
                intent: "pause".into(),
                ..Default::default()
            },
            Control {
                stopped_services: vec!["service-v1".into()],
                ..Default::default()
            },
        ] {
            atomic_write(&path, &serde_json::to_vec(&control).unwrap()).unwrap();
            assert!(
                ledger
                    .send(
                        "llm",
                        "summary",
                        "https://example.test",
                        &Value::Null,
                        || panic!("blocked request sent"),
                        |_| Ok(())
                    )
                    .is_err()
            );
        }
        assert!(receipts(dir.path()).unwrap().is_empty());
    }
}
