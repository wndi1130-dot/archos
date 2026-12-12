//! ArchOS Multi-Agent Run Hub & Lossless Cursor SSE Streaming (`agent_hub.rs`).
//!
//! Hardened against COS GPT-6.2 Sol high audit `1b8dce6c` (SEC-02/03, VSM-01..04, UI-02, TEST-01):
//! - **VSM-01**: Same-thread concurrent runs rejected fail-closed with `409 THREAD_BUSY`.
//! - **VSM-02**: Active threads with a live `active_run_id` are never evicted; terminal writes verify
//!   run ownership before mutating thread turns.
//! - **VSM-03**: Tracks `oldest_seq` on ring-buffer eviction (`MAX_EVENTS_PER_RUN = 2000`) and
//!   returns `410 Gone (CURSOR_EXPIRED)` when a client's `after_seq` fell behind the buffer window.
//! - **VSM-04**: Worker threads hold `Weak<AgentRunHub>` (zero strong-Arc reference cycle), and
//!   both `shutdown()` and `Drop` cancel all active runs immediately.
//! - **SEC-02 / UI-02**: Every persisted `ChatHistoryTurn` records its own `run_id`, `adapter`,
//!   `adapter_name`, `price_mode`, and `model` for strict policy filtering & honest UI rendering.

use arch_acp::chat_runner::{
    ChatAgentKind, ChatHistoryTurn, ChatStreamEvent, ChatTurnRequest, DEFAULT_CHAT_TIMEOUT_SECS,
    MAX_CHAT_PROMPT_BYTES, MAX_CHAT_TIMEOUT_SECS, MIN_CHAT_TIMEOUT_SECS, execute_chat_turn,
    validate_adapter_policy, validate_model_id,
};
use arch_redact::PriceBlindMode;
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};

pub const MAX_THREADS: usize = 32;
pub const MAX_RUNS: usize = 64;
pub const MAX_EVENTS_PER_RUN: usize = 2_000;
pub const MAX_TURNS_PER_THREAD: usize = 32;
pub const MAX_CONCURRENT_AGENT_RUNS: usize = 2;
const SSE_HEARTBEAT_SECS: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AgentRunState {
    Queued,
    Running,
    Completed,
    Cancelled,
    Failed,
}

impl AgentRunState {
    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SequencedEvent {
    pub seq: u64,
    pub event: ChatStreamEvent,
}

struct AgentRunRecord {
    run_id: String,
    thread_id: String,
    adapter: ChatAgentKind,
    adapter_name: String,
    price_mode: String,
    model: Option<String>,
    prompt_preview: String,
    state: AgentRunState,
    started_at_utc: String,
    finished_at_utc: Option<String>,
    elapsed_ms: u64,
    cancel_flag: Arc<AtomicBool>,
    events: VecDeque<SequencedEvent>,
    oldest_seq: u64,
    next_seq: u64,
    notify: Arc<Notify>,
}

struct AgentThreadRecord {
    thread_id: String,
    title: String,
    adapter: ChatAgentKind,
    price_mode: String,
    model: Option<String>,
    created_at_utc: String,
    updated_at_utc: String,
    active_run_id: Option<String>,
    turns: Vec<ChatHistoryTurn>,
}

#[derive(Default)]
struct HubInner {
    threads: BTreeMap<String, AgentThreadRecord>,
    thread_order: VecDeque<String>,
    runs: BTreeMap<String, AgentRunRecord>,
    run_order: VecDeque<String>,
}

pub struct AgentRunHub {
    inner: Mutex<HubInner>,
    run_sem: Arc<Semaphore>,
    id_seq: AtomicU64,
    shutting_down: AtomicBool,
}

impl Drop for AgentRunHub {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct RunStartSummary {
    pub run_id: String,
    pub thread_id: String,
    pub adapter: ChatAgentKind,
    pub adapter_name: String,
    pub price_mode: String,
    pub model: Option<String>,
    pub state: AgentRunState,
    pub started_at_utc: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RunCancelSummary {
    pub run_id: String,
    pub state: AgentRunState,
    pub cancel_requested: bool,
    pub already_terminal: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ThreadSummary {
    pub thread_id: String,
    pub title: String,
    pub adapter: ChatAgentKind,
    pub adapter_name: String,
    pub price_mode: String,
    pub model: Option<String>,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub active_run_id: Option<String>,
    pub turns: Vec<ChatHistoryTurn>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RunMetaSummary {
    pub run_id: String,
    pub thread_id: String,
    pub adapter: ChatAgentKind,
    pub adapter_name: String,
    pub price_mode: String,
    pub model: Option<String>,
    pub prompt_preview: String,
    pub state: AgentRunState,
    pub started_at_utc: String,
    pub finished_at_utc: Option<String>,
    pub elapsed_ms: u64,
    pub event_count: usize,
    pub oldest_seq: u64,
    pub last_seq: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct HubListResponse {
    pub active_run_count: usize,
    pub max_concurrent_runs: usize,
    pub threads: Vec<ThreadSummary>,
    pub runs: Vec<RunMetaSummary>,
}

pub struct StartRunInput {
    pub adapter: ChatAgentKind,
    pub price_mode: PriceBlindMode,
    pub price_mode_label: String,
    pub model: Option<String>,
    pub prompt: String,
    pub thread_id: Option<String>,
    pub xlsx_bytes: Option<Vec<u8>>,
    pub xlsx_name: Option<String>,
    pub after_xlsx_bytes: Option<Vec<u8>>,
    pub after_xlsx_name: Option<String>,
    pub timeout_secs: Option<u64>,
    pub run_compiler_gate_demo: bool,
    pub review_only: bool,
    pub now_utc: String,
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn clip_preview(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.trim().chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
    }
    out
}

impl AgentRunHub {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HubInner::default()),
            run_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_AGENT_RUNS)),
            id_seq: AtomicU64::new(1),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// Explicitly cancel all live runs and wake all SSE subscribers (COS VSM-04).
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        if let Ok(guard) = self.inner.lock() {
            for run in guard.runs.values() {
                if !run.state.is_terminal() {
                    run.cancel_flag.store(true, Ordering::Release);
                    run.notify.notify_waiters();
                }
            }
        }
    }

    fn next_id(&self, prefix: &str) -> String {
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        let mut rnd = [0u8; 4];
        let _ = getrandom::fill(&mut rnd);
        format!(
            "{prefix}-{seq:04}-{:02x}{:02x}{:02x}{:02x}",
            rnd[0], rnd[1], rnd[2], rnd[3]
        )
    }

    pub fn start_run(
        self: &Arc<Self>,
        input: StartRunInput,
    ) -> Result<RunStartSummary, (StatusCode, &'static str, String)> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "HUB_SHUTTING_DOWN",
                "서버가 종료 중이어서 새 실행을 시작할 수 없습니다.".to_owned(),
            ));
        }
        let prompt_trimmed = input.prompt.trim();
        if prompt_trimmed.is_empty() || input.prompt.len() > MAX_CHAT_PROMPT_BYTES {
            return Err((
                StatusCode::BAD_REQUEST,
                "INVALID_PROMPT",
                format!("프롬프트는 1~{MAX_CHAT_PROMPT_BYTES}바이트 범위여야 합니다."),
            ));
        }
        if let Err((code, msg)) = validate_adapter_policy(input.adapter, &input.price_mode) {
            let status = if code == "OFF_MODE_LOCAL_ONLY" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::FORBIDDEN
            };
            return Err((status, code, msg));
        }
        let validated_model = validate_model_id(input.model.as_deref())
            .map_err(|e| (StatusCode::BAD_REQUEST, "INVALID_MODEL_ID", e))?;

        let thread_id = if let Some(tid) = input.thread_id.as_deref() {
            let t = tid.trim();
            if t.is_empty() {
                self.next_id("thr")
            } else if !is_valid_id(t) {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "INVALID_THREAD_ID",
                    "thread_id는 ASCII 영숫자, '-', '_' (1..=48자)만 허용됩니다.".to_owned(),
                ));
            } else {
                t.to_owned()
            }
        } else {
            self.next_id("thr")
        };

        let Ok(permit) = Arc::clone(&self.run_sem).try_acquire_owned() else {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "AGENT_BUSY",
                format!(
                    "동시 에이전트 실행 한도({MAX_CONCURRENT_AGENT_RUNS}건)에 도달했습니다. 진행 중인 실행이 끝나거나 중단한 뒤 다시 시도해 주세요."
                ),
            ));
        };

        let run_id = self.next_id("run");
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());
        let adapter_name = input.adapter.display_name().to_owned();
        let prompt_preview = clip_preview(prompt_trimmed, 72);
        let timeout_secs = input
            .timeout_secs
            .unwrap_or(DEFAULT_CHAT_TIMEOUT_SECS)
            .clamp(MIN_CHAT_TIMEOUT_SECS, MAX_CHAT_TIMEOUT_SECS);

        let history_snapshot: Vec<ChatHistoryTurn>;
        {
            let mut guard = self.inner.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "HUB_LOCK_POISONED",
                    "실행 허브 잠금 오류".to_owned(),
                )
            })?;

            // COS VSM-01: forbid concurrent runs on the same thread!
            if let Some(existing) = guard.threads.get(&thread_id)
                && let Some(ref cur_run) = existing.active_run_id
                && guard
                    .runs
                    .get(cur_run)
                    .is_some_and(|r| !r.state.is_terminal())
            {
                return Err((
                    StatusCode::CONFLICT,
                    "THREAD_BUSY",
                    format!(
                        "스레드 '{thread_id}'에서 이미 실행({cur_run})이 진행 중입니다. 완료되거나 중단한 뒤 다시 전송해 주세요."
                    ),
                ));
            }

            // COS VSM-02: evict only idle threads when at MAX_THREADS capacity!
            if !guard.threads.contains_key(&thread_id) {
                while guard.thread_order.len() >= MAX_THREADS {
                    if let Some(idx) = guard.thread_order.iter().position(|tid| {
                        guard
                            .threads
                            .get(tid)
                            .is_none_or(|t| t.active_run_id.is_none())
                    }) {
                        if let Some(old_tid) = guard.thread_order.remove(idx) {
                            guard.threads.remove(&old_tid);
                        }
                    } else {
                        break;
                    }
                }
                guard.thread_order.push_back(thread_id.clone());
                guard.threads.insert(
                    thread_id.clone(),
                    AgentThreadRecord {
                        thread_id: thread_id.clone(),
                        title: clip_preview(prompt_trimmed, 36),
                        adapter: input.adapter,
                        price_mode: input.price_mode_label.clone(),
                        model: validated_model.clone(),
                        created_at_utc: input.now_utc.clone(),
                        updated_at_utc: input.now_utc.clone(),
                        active_run_id: Some(run_id.clone()),
                        turns: Vec::new(),
                    },
                );
            }
            if let Some(thread) = guard.threads.get_mut(&thread_id) {
                history_snapshot = thread.turns.clone();
                thread.adapter = input.adapter;
                thread.price_mode.clone_from(&input.price_mode_label);
                thread.model.clone_from(&validated_model);
                thread.updated_at_utc.clone_from(&input.now_utc);
                thread.active_run_id = Some(run_id.clone());
                // COS SEC-02 / UI-02: record exact per-turn security metadata!
                thread.turns.push(ChatHistoryTurn {
                    role: "user".to_owned(),
                    text: prompt_trimmed.to_owned(),
                    run_id: Some(run_id.clone()),
                    adapter: Some(input.adapter),
                    adapter_name: Some(adapter_name.clone()),
                    price_mode: Some(input.price_mode_label.clone()),
                    model: validated_model.clone(),
                });
                if thread.turns.len() > MAX_TURNS_PER_THREAD {
                    let drop_n = thread.turns.len() - MAX_TURNS_PER_THREAD;
                    thread.turns.drain(..drop_n);
                }
            } else {
                history_snapshot = Vec::new();
            }

            // Evict oldest finished run if at capacity (never evict a live running run!)
            while guard.run_order.len() >= MAX_RUNS {
                if let Some(idx) = guard
                    .run_order
                    .iter()
                    .position(|id| guard.runs.get(id).is_none_or(|r| r.state.is_terminal()))
                {
                    if let Some(evicted) = guard.run_order.remove(idx) {
                        guard.runs.remove(&evicted);
                    }
                } else {
                    break;
                }
            }

            guard.run_order.push_back(run_id.clone());
            guard.runs.insert(
                run_id.clone(),
                AgentRunRecord {
                    run_id: run_id.clone(),
                    thread_id: thread_id.clone(),
                    adapter: input.adapter,
                    adapter_name: adapter_name.clone(),
                    price_mode: input.price_mode_label.clone(),
                    model: validated_model.clone(),
                    prompt_preview,
                    state: AgentRunState::Queued,
                    started_at_utc: input.now_utc.clone(),
                    finished_at_utc: None,
                    elapsed_ms: 0,
                    cancel_flag: Arc::clone(&cancel_flag),
                    events: VecDeque::new(),
                    oldest_seq: 1,
                    next_seq: 1,
                    notify: Arc::clone(&notify),
                },
            );
        }

        let summary = RunStartSummary {
            run_id: run_id.clone(),
            thread_id: thread_id.clone(),
            adapter: input.adapter,
            adapter_name,
            price_mode: input.price_mode_label.clone(),
            model: validated_model.clone(),
            state: AgentRunState::Queued,
            started_at_utc: input.now_utc,
        };

        let turn_req = ChatTurnRequest {
            run_id,
            thread_id,
            adapter: input.adapter,
            price_mode: input.price_mode,
            price_mode_label: input.price_mode_label,
            model: validated_model,
            prompt: prompt_trimmed.to_owned(),
            history: history_snapshot,
            xlsx_bytes: input.xlsx_bytes,
            xlsx_name: input.xlsx_name,
            after_xlsx_bytes: input.after_xlsx_bytes,
            after_xlsx_name: input.after_xlsx_name,
            timeout_secs,
            run_compiler_gate_demo: input.run_compiler_gate_demo,
            review_only: input.review_only,
        };

        // COS VSM-04: worker holds Weak<AgentRunHub> so Hub Drop fires cleanly on server exit!
        let hub_weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            run_worker_thread(hub_weak, turn_req, cancel_flag, permit);
        });

        Ok(summary)
    }

    pub(crate) fn push_event(&self, run_id: &str, event: ChatStreamEvent, now_utc: &str) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        let mut assistant_turn: Option<(String, ChatHistoryTurn)> = None;
        let mut clear_active_thread: Option<String> = None;

        if let Some(run) = guard.runs.get_mut(run_id) {
            if run.state.is_terminal() {
                return;
            }
            match &event {
                ChatStreamEvent::RunStarted { .. } => {
                    run.state = AgentRunState::Running;
                }
                ChatStreamEvent::RunCompleted {
                    elapsed_ms,
                    final_text,
                    ..
                } => {
                    run.state = AgentRunState::Completed;
                    run.elapsed_ms = *elapsed_ms;
                    run.finished_at_utc = Some(now_utc.to_owned());
                    clear_active_thread = Some(run.thread_id.clone());
                    if !final_text.trim().is_empty() {
                        assistant_turn = Some((
                            run.thread_id.clone(),
                            ChatHistoryTurn {
                                role: "assistant".to_owned(),
                                text: final_text.clone(),
                                run_id: Some(run.run_id.clone()),
                                adapter: Some(run.adapter),
                                adapter_name: Some(run.adapter_name.clone()),
                                price_mode: Some(run.price_mode.clone()),
                                model: run.model.clone(),
                            },
                        ));
                    }
                }
                ChatStreamEvent::RunCancelled { elapsed_ms, .. } => {
                    run.state = AgentRunState::Cancelled;
                    run.elapsed_ms = *elapsed_ms;
                    run.finished_at_utc = Some(now_utc.to_owned());
                    clear_active_thread = Some(run.thread_id.clone());
                }
                ChatStreamEvent::RunFailed { elapsed_ms, .. } => {
                    run.state = AgentRunState::Failed;
                    run.elapsed_ms = *elapsed_ms;
                    run.finished_at_utc = Some(now_utc.to_owned());
                    clear_active_thread = Some(run.thread_id.clone());
                }
                _ => {
                    if run.state == AgentRunState::Queued {
                        run.state = AgentRunState::Running;
                    }
                }
            }

            let seq = run.next_seq;
            run.next_seq = run.next_seq.saturating_add(1);
            if run.events.len() >= MAX_EVENTS_PER_RUN {
                let _ = run.events.pop_front();
                if let Some(front) = run.events.front() {
                    run.oldest_seq = front.seq;
                }
            }
            run.events.push_back(SequencedEvent { seq, event });
            if run.events.len() == 1 {
                run.oldest_seq = seq;
            }
            run.notify.notify_waiters();
        }

        // COS VSM-02: verify thread ownership before mutating thread turns or active_run_id!
        if let Some((tid, turn)) = assistant_turn
            && let Some(thread) = guard.threads.get_mut(&tid)
            && thread.active_run_id.as_deref() == Some(run_id)
        {
            thread.updated_at_utc = now_utc.to_owned();
            thread.turns.push(turn);
            if thread.turns.len() > MAX_TURNS_PER_THREAD {
                let drop_n = thread.turns.len() - MAX_TURNS_PER_THREAD;
                thread.turns.drain(..drop_n);
            }
        }
        if let Some(tid) = clear_active_thread
            && let Some(thread) = guard.threads.get_mut(&tid)
            && thread.active_run_id.as_deref() == Some(run_id)
        {
            thread.active_run_id = None;
        }
    }

    pub fn cancel_run(
        &self,
        run_id: &str,
    ) -> Result<RunCancelSummary, (StatusCode, &'static str, String)> {
        if !is_valid_id(run_id) {
            return Err((
                StatusCode::BAD_REQUEST,
                "INVALID_RUN_ID",
                "유효하지 않은 run_id 형식입니다.".to_owned(),
            ));
        }
        let guard = self.inner.lock().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "HUB_LOCK_POISONED",
                "실행 허브 잠금 오류".to_owned(),
            )
        })?;
        let Some(run) = guard.runs.get(run_id) else {
            return Err((
                StatusCode::NOT_FOUND,
                "RUN_NOT_FOUND",
                format!("실행 ID '{run_id}'를 찾을 수 없습니다."),
            ));
        };
        let already_terminal = run.state.is_terminal();
        if !already_terminal {
            run.cancel_flag.store(true, Ordering::Release);
            run.notify.notify_waiters();
        }
        Ok(RunCancelSummary {
            run_id: run.run_id.clone(),
            state: run.state,
            cancel_requested: !already_terminal,
            already_terminal,
        })
    }

    pub fn list_snapshot(&self) -> Result<HubListResponse, (StatusCode, &'static str, String)> {
        let guard = self.inner.lock().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "HUB_LOCK_POISONED",
                "실행 허브 잠금 오류".to_owned(),
            )
        })?;
        let active_run_count = guard
            .runs
            .values()
            .filter(|r| !r.state.is_terminal())
            .count();

        let threads: Vec<ThreadSummary> = guard
            .thread_order
            .iter()
            .rev()
            .filter_map(|tid| guard.threads.get(tid))
            .map(|t| ThreadSummary {
                thread_id: t.thread_id.clone(),
                title: t.title.clone(),
                adapter: t.adapter,
                adapter_name: t.adapter.display_name().to_owned(),
                price_mode: t.price_mode.clone(),
                model: t.model.clone(),
                created_at_utc: t.created_at_utc.clone(),
                updated_at_utc: t.updated_at_utc.clone(),
                active_run_id: t.active_run_id.clone(),
                turns: t.turns.clone(),
            })
            .collect();

        let runs: Vec<RunMetaSummary> = guard
            .run_order
            .iter()
            .rev()
            .filter_map(|rid| guard.runs.get(rid))
            .map(|r| RunMetaSummary {
                run_id: r.run_id.clone(),
                thread_id: r.thread_id.clone(),
                adapter: r.adapter,
                adapter_name: r.adapter_name.clone(),
                price_mode: r.price_mode.clone(),
                model: r.model.clone(),
                prompt_preview: r.prompt_preview.clone(),
                state: r.state,
                started_at_utc: r.started_at_utc.clone(),
                finished_at_utc: r.finished_at_utc.clone(),
                elapsed_ms: r.elapsed_ms,
                event_count: r.events.len(),
                oldest_seq: r.oldest_seq,
                last_seq: r.next_seq.saturating_sub(1),
            })
            .collect();

        Ok(HubListResponse {
            active_run_count,
            max_concurrent_runs: MAX_CONCURRENT_AGENT_RUNS,
            threads,
            runs,
        })
    }

    fn inspect_stream_window(
        &self,
        run_id: &str,
        after_seq: u64,
    ) -> Result<Arc<Notify>, (StatusCode, &'static str, String)> {
        let guard = self.inner.lock().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "HUB_LOCK_POISONED",
                "실행 허브 잠금 오류".to_owned(),
            )
        })?;
        let Some(run) = guard.runs.get(run_id) else {
            return Err((
                StatusCode::NOT_FOUND,
                "RUN_NOT_FOUND",
                format!("실행 ID '{run_id}'를 찾을 수 없습니다."),
            ));
        };
        // COS VSM-03: fail closed with 410 CURSOR_EXPIRED when ring buffer already evicted past after_seq!
        if !run.events.is_empty() && after_seq.saturating_add(1) < run.oldest_seq {
            return Err((
                StatusCode::GONE,
                "CURSOR_EXPIRED",
                format!(
                    "요청 커서(after_seq={after_seq})가 링버퍼 보존 구간(oldest_seq={})보다 이전입니다. 스레드 목록을 새로고침해 복구하세요.",
                    run.oldest_seq
                ),
            ));
        }
        Ok(Arc::clone(&run.notify))
    }

    fn poll_after(
        &self,
        run_id: &str,
        after_seq: u64,
    ) -> Option<(Vec<SequencedEvent>, bool, bool)> {
        let guard = self.inner.lock().ok()?;
        let run = guard.runs.get(run_id)?;
        let expired = !run.events.is_empty() && after_seq.saturating_add(1) < run.oldest_seq;
        let batch: Vec<SequencedEvent> = run
            .events
            .iter()
            .filter(|ev| ev.seq > after_seq)
            .cloned()
            .collect();
        Some((batch, run.state.is_terminal(), expired))
    }

    /// Build a lossless `text/event-stream` HTTP response starting strictly after `after_seq`.
    pub fn stream_events_response(
        self: &Arc<Self>,
        run_id: &str,
        after_seq: u64,
    ) -> Result<Response, (StatusCode, &'static str, String)> {
        if !is_valid_id(run_id) {
            return Err((
                StatusCode::BAD_REQUEST,
                "INVALID_RUN_ID",
                "유효하지 않은 run_id 형식입니다.".to_owned(),
            ));
        }
        let notify = self.inspect_stream_window(run_id, after_seq)?;

        let (tx, rx) = mpsc::channel::<Result<String, Infallible>>(64);
        let hub = Arc::clone(self);
        let rid = run_id.to_owned();

        tokio::spawn(async move {
            let mut cursor = after_seq;
            loop {
                // Register waiter BEFORE polling the ring buffer so concurrent notify_waiters()
                // calls can never be lost between poll_after() and awaiting!
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();

                let Some((batch, is_terminal, expired)) = hub.poll_after(&rid, cursor) else {
                    break;
                };
                if expired {
                    let gap_frame = format!(
                        "event: cursor.expired\ndata: {}\n\n",
                        json!({"code": "CURSOR_EXPIRED", "after_seq": cursor})
                    );
                    let _ = tx.send(Ok(gap_frame)).await;
                    break;
                }
                let mut sent_terminal = false;
                for item in batch {
                    cursor = item.seq;
                    if item.event.is_terminal() {
                        sent_terminal = true;
                    }
                    let frame = format_sse_frame(&item);
                    if tx.send(Ok(frame)).await.is_err() {
                        return;
                    }
                }
                if is_terminal || sent_terminal {
                    break;
                }
                if tokio::time::timeout(Duration::from_secs(SSE_HEARTBEAT_SECS), notified)
                    .await
                    .is_err()
                    && tx.send(Ok(": keep-alive\n\n".to_owned())).await.is_err()
                {
                    return;
                }
            }
        });

        let body = Body::from_stream(ChannelStream(rx));
        let mut resp = (StatusCode::OK, body).into_response();
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, no-cache"),
        );
        resp.headers_mut().insert(
            header::HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
        Ok(resp)
    }

    #[cfg(test)]
    pub(crate) fn inject_synthetic_events_for_test(&self, run_id: &str, count: usize) {
        let ts = utc_now_rfc3339_local();
        for i in 0..count {
            self.push_event(
                run_id,
                ChatStreamEvent::AssistantDelta {
                    text: format!("d{i}"),
                },
                &ts,
            );
        }
    }
}

struct ChannelStream(mpsc::Receiver<Result<String, Infallible>>);

impl Stream for ChannelStream {
    type Item = Result<String, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

fn format_sse_frame(item: &SequencedEvent) -> String {
    let payload = json!({
        "seq": item.seq,
        "event": item.event,
    });
    let data = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());
    format!(
        "id: {}\nevent: {}\ndata: {data}\n\n",
        item.seq,
        item.event.sse_event_name()
    )
}

fn utc_now_rfc3339_local() -> String {
    let total_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (total_secs / 86_400).cast_signed();
    let rem = total_secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned();
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn run_worker_thread(
    hub_weak: Weak<AgentRunHub>,
    req: ChatTurnRequest,
    cancel_flag: Arc<AtomicBool>,
    _permit: OwnedSemaphorePermit,
) {
    let run_id = req.run_id.clone();
    let mut saw_terminal = false;
    execute_chat_turn(&req, &cancel_flag, |ev| {
        if ev.is_terminal() {
            saw_terminal = true;
        }
        if let Some(hub) = hub_weak.upgrade() {
            let ts = utc_now_rfc3339_local();
            hub.push_event(&run_id, ev, &ts);
        } else {
            // Hub dropped — cancel immediately so child process terminates!
            cancel_flag.store(true, Ordering::Release);
        }
    });
    if !saw_terminal && let Some(hub) = hub_weak.upgrade() {
        let ts = utc_now_rfc3339_local();
        hub.push_event(
            &run_id,
            ChatStreamEvent::RunFailed {
                code: "UNEXPECTED_EXIT".to_owned(),
                message: "에이전트 실행이 종료 이벤트 없이 종료되었습니다.".to_owned(),
                elapsed_ms: 0,
            },
            &ts,
        );
    }
}
