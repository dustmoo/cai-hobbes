// Dioxus Signal types are held across .await — not real locks, just Dioxus marker types.
#![allow(clippy::await_holding_invalid_type)]

use super::chat_input::ChatInput;
use super::confirm_delete_modal::ConfirmDeleteModal;
use super::continuation_controller::ContinuationController;
use super::forget_memory_modal::ForgetMemoryModal;
use super::message_list::MessageList;
use super::new_chat_memory_modal::NewChatMemoryModal;
use super::quick_fix::QuickFix;
use super::shared::{DraftContext, MessageCaption, MessageContent, SessionIdContext, StreamMessage};
use crate::components::markdown_renderer::{MarkdownRenderer, ThinkingMarkdownRenderer};
use crate::components::stream_manager::StreamManagerContext;
use crate::context::permissions::PermissionManager;
use crate::context::prompt_builder::PromptBuilder;
use crate::session::ActiveContext;
use crate::session_events::{log_event, SessionEvent};
use crate::settings::Settings;
use dioxus::html::geometry::euclid::Rect;
use dioxus::prelude::*;
use dioxus_free_icons::{icons::fi_icons, Icon};
use feature_clipboard::copy_to_clipboard;
use hobbes_core::models::Attachment;
use lazy_static::lazy_static;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::html::{styled_line_to_highlighted_html, IncludeBackground};
use syntect::parsing::SyntaxSet;
use tokio::sync::mpsc;
use tokio::time::sleep;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct SelectionData {
    text: String,
    #[serde(default)]
    markdown: String,
    #[serde(default)]
    top: f64,
    #[serde(default)]
    left: f64,
    #[serde(default)]
    hide: bool,
}

lazy_static! {
    static ref SYNTAX_SET: SyntaxSet = SyntaxSet::load_defaults_newlines();
    static ref THEME_SET: ThemeSet = ThemeSet::load_defaults();
    static ref THEME: &'static Theme = &THEME_SET.themes["base16-ocean.dark"];
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub text_selection: String,
    pub start_offset: usize,
    pub end_offset: usize,
    pub comment: String,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: uuid::Uuid,
    pub author: String,
    pub content: MessageContent,
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub comments: Vec<Comment>,
    #[serde(default = "chrono::Utc::now")]
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Token usage data and cost for this message
    #[serde(default)]
    pub usage: Option<crate::components::shared::UsageData>,
}

#[derive(Clone, Copy)]
pub struct ExpansionStateContext(pub Signal<HashMap<String, bool>>);

/// Heartbeat events about work this chat dispatched, for the turn briefing
/// (the briefing keeps the ones newer than the previous turn).
fn heartbeat_briefing_events(session_id: &str, unattended: bool) -> Vec<crate::heartbeat::HeartbeatEvent> {
    let since = chrono::Utc::now() - chrono::Duration::days(crate::heartbeat::state::EVENT_MAX_AGE_DAYS);
    let state = crate::heartbeat::HEARTBEAT.peek();
    // A wake's own message already lists these.
    if crate::system_sessions::is_current(session_id) && unattended {
        return Vec::new();
    }
    // A rotated system session also owns what its archives dispatched.
    let ids = crate::system_sessions::lineage_of(session_id);
    state
        .events_for_session_since(&ids, since)
        .into_iter()
        .cloned()
        .collect()
}

/// The origin a resumed approval continues under: the strictest of the
/// resumed calls' own stamps (`builtin_tools::effective_origin`; unattended
/// over voice over typed, `TurnOrigin::strictness`), else the person's.
/// Never read from the session's current turn, so a typed turn started
/// while the approval waited can't loosen it — and a voice turn's
/// continuation stays under the call risk gate.
pub(crate) fn resumed_turn_origin<'a>(
    calls: impl IntoIterator<Item = &'a crate::components::shared::ToolCall>,
    session_id: &str,
) -> crate::session::TurnOrigin {
    calls
        .into_iter()
        .map(|tc| crate::components::builtin_tools::effective_origin(tc, session_id))
        .max_by_key(|o| o.strictness())
        .unwrap_or_default()
}

/// How long a reachable profile whose Composio connect failed is left alone
/// before the next prompt build tries it again.
const REACH_CONNECT_RETRY: std::time::Duration = std::time::Duration::from_secs(300);

/// Reachable profiles whose last connect failed, and when.
static REACH_CONNECT_FAILED: std::sync::Mutex<Option<HashMap<String, std::time::Instant>>> =
    std::sync::Mutex::new(None);

/// Whether a prompt build should try to connect reachable `profile_id` now:
/// not while a recent attempt's failure is still within [`REACH_CONNECT_RETRY`].
fn reach_connect_due(profile_id: &str, now: std::time::Instant) -> bool {
    let guard = REACH_CONNECT_FAILED.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .as_ref()
        .and_then(|m| m.get(profile_id))
        .is_none_or(|failed| now.duration_since(*failed) >= REACH_CONNECT_RETRY)
}

/// Note how a reach connect went: a failure starts the back-off, a success
/// clears it.
fn record_reach_connect(profile_id: &str, ok: bool, now: std::time::Instant) {
    let mut guard = REACH_CONNECT_FAILED.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if ok {
        map.remove(profile_id);
    } else {
        map.insert(profile_id.to_string(), now);
    }
}

/// A continuation that obeyed a stop request ends its turn: nothing streams
/// for the session any more (the approval resume marks it streaming before
/// its continuation), the UI and queue drain are told.
fn end_stopped_continuation(stream_manager: StreamManagerContext, session_id: &str) {
    let mut streaming = stream_manager.streaming_sessions;
    if streaming.peek().contains(session_id) && stream_manager.active_message_for_session(session_id).is_none() {
        streaming.write().remove(session_id);
    }
    let mut activity = stream_manager.stream_activity;
    *activity.write() += 1;
    crate::components::chat_queue::request_drain();
}

/// Approvals that can resume now, and those whose chat still has a turn in
/// flight (they wait in the approval set and resume when it ends).
pub(crate) fn split_resumable(waiting: Vec<String>, in_flight: impl Fn(&str) -> bool) -> (Vec<String>, Vec<String>) {
    waiting.into_iter().partition(|id| !in_flight(id))
}

/// The origin a no-tools continuation (an approved skill, "analyse now")
/// runs under: the strictest its approvals recorded
/// (`continuation_controller::record_approval_origin`, consumed here), else
/// — an unstamped legacy skill — the newest stamped call
/// ([`raising_turn_origin`]).
pub(crate) fn no_tools_continuation_origin(
    session_id: &str,
    session: Option<&crate::session::Session>,
) -> crate::session::TurnOrigin {
    use crate::components::continuation_controller::{strictest, take_approval_origins};
    strictest(take_approval_origins(session_id))
        .or_else(|| session.map(raising_turn_origin))
        .unwrap_or_default()
}

/// The origin a resume with tool calls continues under: the calls' own
/// stamps ([`resumed_turn_origin`]) and any approval recorded for the
/// session meanwhile (consumed here, so none outlives this resume), the
/// strictest winning.
pub(crate) fn tools_resume_origin<'a>(
    calls: impl IntoIterator<Item = &'a crate::components::shared::ToolCall>,
    session_id: &str,
) -> crate::session::TurnOrigin {
    use crate::components::continuation_controller::{strictest, take_approval_origins};
    let recorded = take_approval_origins(session_id);
    strictest(std::iter::once(resumed_turn_origin(calls, session_id)).chain(recorded)).unwrap_or_default()
}

/// The origin of the turn that raised the session's latest stamped call
/// (a tool call, a held approval, a skill call): what a continuation with
/// no calls left to run (an approved skill) continues under. Falls back to
/// the session's recorded turn when nothing is stamped.
pub(crate) fn raising_turn_origin(session: &crate::session::Session) -> crate::session::TurnOrigin {
    use crate::components::shared::MessageContent as C;
    session
        .messages
        .iter()
        .rev()
        .find_map(|m| match &m.content {
            C::ToolCall(tc) | C::PermissionRequest(tc) => tc.origin,
            C::SkillCall(sc) | C::SkillPermissionRequest(sc) => sc.origin,
            _ => None,
        })
        .unwrap_or(session.turn_origin)
}

// The main ChatWindow component
#[component]
pub fn ChatWindow(
    on_content_resize: EventHandler<Rect<f64, f64>>,
    on_interaction: EventHandler<()>,
) -> Element {
    let mut session_state = consume_context::<Signal<crate::session::SessionState>>();
    let mut settings = use_context::<Signal<Settings>>();
    let mcp_manager = use_context::<Signal<crate::mcp::manager::McpManager>>();
    let mcp_context_signal = use_context::<Signal<crate::mcp::manager::McpContext>>();
    let permission_manager = use_context::<Signal<PermissionManager>>();
    let skill_registry = use_context::<Signal<crate::skills::SkillRegistry>>();
    let planner_state = use_context::<Signal<crate::todo::PlannerState>>();
    let mut chat_command = use_context::<Signal<Option<super::chat_input::ChatCommand>>>();

    // Shared expansion state for <details> blocks in MarkdownRenderer.
    // Key format: "message_id:block_index"
    let expansion_state = use_signal(HashMap::<String, bool>::new);
    use_context_provider(|| ExpansionStateContext(expansion_state));

    // Consume current_session_id from global context
    let SessionIdContext(current_session_id_signal) = use_context::<SessionIdContext>();
    let current_target_id = current_session_id_signal;

    // Now provide draft via a unique context type to avoid collisions
    let draft = use_signal(|| "".to_string());
    use_context_provider(|| DraftContext(draft));

    let mut container_element = use_signal(|| None as Option<Rc<MountedData>>);
    let mut stream_manager = consume_context::<StreamManagerContext>();
    let mut continuation_controller = consume_context::<Signal<ContinuationController>>();
    let mut is_initial_load = use_signal(|| true);
    let mut last_session_id = use_signal(|| session_state.read().active_session_id.clone());
    let mut stream_update_trigger = use_signal(|| 0);
    let mut show_scroll_button = use_signal(|| false);
    // Set true when the user explicitly sends a message so the scroll effect
    // force-scrolls regardless of the is_near_bottom threshold.
    let mut user_just_sent = use_signal(|| false);

    // Shared helper: fetch fresh MCP context for a session and update its active_context.
    // Returns the fetched McpContext for downstream use (e.g. passing to send_prompt_to_llm).
    let fetch_fresh_mcp_context = move |target_id: String, settings_snapshot: Settings| async move {
        // The turn's scope (profile_reach::turn_scope_for), as dispatch uses:
        // its home's id, or — with no profile to act in — a context stripped
        // of every Composio tool below.
        let scope = {
            let state = session_state.read();
            let session = state.sessions.get(&target_id);
            crate::mcp::manager::profile_reach::turn_scope_for(
                &settings_snapshot,
                &target_id,
                session.and_then(|s| s.composio_profile.as_deref()),
                // Not hydrated: home only, as before.
                session.is_none_or(|s| s.profile_locked),
            )
        };
        let profile_id = scope.home_id().map(str::to_string);

        // The manager is a handle of Arcs: clone it out so no Signal guard is
        // held across the awaits below.
        let manager = mcp_manager.peek().clone();
        // ensure_native_client_for_profile can accept name or ID — pass the ID
        if let Some(ref id) = profile_id {
            let _ = manager.ensure_native_client_for_profile(id, &settings_snapshot).await;
        }

        let mut fresh = manager.get_mcp_context(profile_id.clone()).await;
        // No profile to act in: no Composio tools at all (get_mcp_context
        // would still offer a profile-less legacy client, or every profile's).
        if scope.home.is_none() {
            fresh = crate::mcp::manager::profile_reach::without_composio(fresh);
        }
        // Multi-profile reach (Heartbeat / Voice, and every ordinary tab
        // not locked to its home on the chip): the other reachable profiles'
        // Composio tools join the home set, each call naming its profile
        // (mcp::manager::profile_reach). Connected side by side, and a
        // profile whose connect just failed isn't retried on every round
        // (`reach_connect_due`); a call routed to it still connects (and
        // reports a failure) on its own path.
        let reach = scope.reach;
        if reach.len() > 1 {
            let fetches = reach[1..].iter().map(|p| {
                let manager = manager.clone();
                let settings_snapshot = &settings_snapshot;
                async move {
                    if reach_connect_due(&p.id, std::time::Instant::now()) {
                        let ok = manager.ensure_native_client_for_profile(&p.id, settings_snapshot).await.is_ok();
                        record_reach_connect(&p.id, ok, std::time::Instant::now());
                    }
                    let ctx = manager.get_mcp_context(Some(p.id.clone())).await;
                    (p.clone(), ctx)
                }
            });
            let others = futures::future::join_all(fetches).await;
            fresh = crate::mcp::manager::profile_reach::merge_reach(fresh, &reach[0], &others);
        }
        {
            let mut state = session_state.write();
            if let Some(session) = state.sessions.get_mut(&target_id) {
                if !fresh.servers.is_empty() {
                    session.active_context.mcp_tools = Some(fresh.clone());
                } else {
                    session.active_context.mcp_tools = None;
                }
            }
        }
        fresh
    };

    let session = use_memo(move || {
        // Explicitly read both signals to establish reactive subscriptions
        let target_id = current_target_id.read();
        let state = session_state.read();
        state.sessions.get(&*target_id).cloned()
    });

    // Delete modal state
    let mut show_delete_confirm_modal = use_signal(|| false);
    let mut pending_delete_message_id = use_signal(|| None::<String>);
    let mut delete_message_count = use_signal(|| 0);
    // Per-session, not global: a comment or an approval belongs to the tab it
    // was made in, and both survive a tab switch while work is in flight.
    let mut has_new_comments = use_signal(std::collections::HashSet::<String>::new);
    // The global approval signal (see `tool_call_display::APPROVED_SESSIONS`),
    // so Approve clicks outside this tree (Agent time panel, decision queue)
    // reach the same resume effect below. Still provided as context for the
    // existing consumers under this component.
    let mut has_pending_approvals = crate::components::tool_call_display::APPROVED_SESSIONS.signal();
    // Tool-call message ids currently being executed by the approval effect.
    // Approval-pending and executing calls are both `ToolCallStatus::Running`
    // (the status enum is matched in ~190 places, so a new variant is not
    // worth the churn), which means a second approval in the same session
    // would otherwise re-collect a call already in flight and run it twice.
    // Ids are claimed in the collecting write and released when the result
    // lands.
    let mut claimed_tool_calls = use_signal(std::collections::HashSet::<uuid::Uuid>::new);
    // Dismiss state for the small-context-window warning banner.
    let mut ctx_window_warning_dismissed = use_signal(|| false);
    use_context_provider(|| has_pending_approvals);

    // New Chat with Memory Modal State
    let mut show_new_chat_memory_modal = use_signal(|| false);
    let mut modal_initial_context = use_signal(ActiveContext::default);
    // The tab the "new chat with memory" modal copied its context from,
    // recorded when it opens: the new tab inherits that tab's summary
    // sources, even if another tab is active by the time Start is clicked.
    let mut modal_source_session = use_signal(|| None::<String>);

    // Forget Memory Modal State
    let mut show_forget_memory_modal = use_signal(|| false);
    let mut forget_modal_context = use_signal(ActiveContext::default);
    let mut modal_optimization_summary = use_signal(|| Option::<String>::None);
    let mut show_forget_confirm_modal = use_signal(|| false);

    let on_interaction = move || {
        show_scroll_button.set(false);
    };

    // Sync mcp_context signal changes to the active session's mcp_tools
    // This ensures the UI updates immediately when tools are loaded/unloaded.
    // The shared context may have been built for another Composio profile
    // (background refreshes follow the global active profile), so it is
    // scoped to this session's profile: a session pinned elsewhere keeps its
    // own profile's Composio tools and toolkit slugs.
    use_effect(move || {
        let global_context = mcp_context_signal.read().clone();
        let settings_read = settings.read();
        let mut state = session_state.write();
        let target_id = current_target_id.read().clone();
        if let Some(session) = state.sessions.get_mut(&target_id) {
            // Same resolution as `fetch_fresh_mcp_context`.
            let scope = crate::mcp::manager::profile_reach::turn_scope(&settings_read, session);
            let profile_id = scope.home_id().map(str::to_string);
            let profile_name = profile_id
                .as_deref()
                .and_then(|id| settings_read.profile_name_for_id(id));
            let scoped = crate::mcp::manager::scope_context_to_profile(
                &global_context,
                session.active_context.mcp_tools.as_ref(),
                profile_id.as_deref(),
                profile_name,
            );
            // A refresh carries only the home profile: keep the session's
            // reach tools (no-op for single-profile sessions).
            let reach_names: Vec<String> = scope.reach.iter().map(|p| p.name.clone()).collect();
            let scoped = crate::mcp::manager::profile_reach::carry_reach(
                scoped,
                session.active_context.mcp_tools.as_ref(),
                &reach_names,
            );
            let scoped = if scope.home.is_none() {
                crate::mcp::manager::profile_reach::without_composio(scoped)
            } else {
                scoped
            };

            if !scoped.servers.is_empty() {
                session.active_context.mcp_tools = Some(scoped);
            } else {
                session.active_context.mcp_tools = None;
            }
        }
    });
    use_effect(move || {
        // By reading the session state here, the effect becomes dependent on it.
        // Any change to messages will cause this to re-run.
        let _ = stream_update_trigger.read();
        // Tool-call cards are written into session_state directly by the
        // StreamManager (no MessageBubble on_content_update fires for them), so
        // subscribe to stream_activity to auto-scroll when they appear/update.
        let _ = stream_manager.stream_activity.read();
        let current_session_id = current_target_id.read().clone();

        let mut is_session_switch = false;
        last_session_id.with_mut(|last_id| {
            if current_session_id != *last_id {
                is_session_switch = true;
                // No force_reset() needed — continuation guards are now
                // session-keyed and don't interfere across tabs.
                *last_id = current_session_id;
            }
        });

        if let Some(element) = container_element.read().clone() {
            spawn(async move {
                // A short delay allows the DOM to render the new message before we measure/scroll.
                sleep(Duration::from_millis(50)).await;

                // First, check if the user is already near the bottom.
                let is_near_bottom = if let Ok(result) = document::eval(r#"
                    const el = document.getElementById('message-list');
                    if (el) {
                        // If the user is within 50px of the bottom, we consider them "at the bottom".
                        const threshold = el.clientHeight * 0.2; // 20% of the viewport height
                        return el.scrollHeight - el.scrollTop - el.clientHeight <= threshold;
                    }
                    // Default to true if the element doesn't exist yet, so we scroll on the first load.
                    return true;
                "#).await {
                    result.as_bool().unwrap_or(true)
                } else {
                    true // Also default to true if the eval fails.
                };

                // Force-scroll when: first load, session switch, user just sent a message,
                // or user is already near the bottom (following a stream).
                let sent = *user_just_sent.read();
                if is_session_switch || *is_initial_load.read() || sent || is_near_bottom {
                    let _ = document::eval(
                        r#"
                        const el = document.getElementById('message-list');
                        if (el) { el.scrollTop = el.scrollHeight; }
                    "#,
                    )
                    .await;
                    if *is_initial_load.read() {
                        is_initial_load.set(false);
                    }
                    if sent {
                        user_just_sent.set(false);
                    }
                }

                // After scrolling, check if the scroll button should be visible.
                let show_button = if let Ok(result) = document::eval(
                    r#"
                    const el = document.getElementById('message-list');
                    if (el) {
                        // Show button if not at the bottom (with a small threshold)
                        return el.scrollHeight - el.scrollTop - el.clientHeight > 10;
                    }
                    return false; // Don't show if element doesn't exist
                "#,
                )
                .await
                {
                    result.as_bool().unwrap_or(false)
                } else {
                    false
                };
                show_scroll_button.set(show_button);

                // Finally, notify the parent component of the new content size.
                if let Ok(rect) = element.get_client_rect().await {
                    on_content_resize.call(rect.cast_unit());
                }
            });
        }
    });

    // Approved tool calls execute here, keyed by the session that OWNS them.
    // The approval signal carries owning session ids, so a tab switch while an
    // MCP call is in flight can never route the result into another chat.
    use_effect(move || {
        // Re-run when a turn ends or a continuation settles, so an approval
        // deferred below resumes then.
        let _ = stream_manager.stream_activity.read();
        let _ = continuation_controller.read().in_flight_sessions();
        let waiting: Vec<String> = has_pending_approvals.read().iter().cloned().collect();
        if waiting.is_empty() {
            return;
        }
        // An approval for a chat whose turn is still in flight waits for that
        // turn to end (it stays in the set): resuming now would run beside
        // it, and its continuation could be suppressed, leaving the approved
        // results with no reply.
        let (pending, deferred) = split_resumable(waiting, |id| stream_manager.turn_in_flight(id));
        if !deferred.is_empty() {
            tracing::debug!(sessions = deferred.len(), "approval resume deferred: a turn is in flight");
        }
        if pending.is_empty() {
            return;
        }
        // Clear what runs now; the re-run this write triggers sees only the
        // deferred ones (still busy: no write, no loop).
        has_pending_approvals.write().retain(|id| !pending.contains(id));

        for owning_id in pending {
            // An archived system session is read-only: no approved call or
            // continuation resumes there (session_rotation).
            if crate::system_sessions::is_archive(&owning_id) {
                tracing::info!(session_id = %owning_id, "resume skipped: archived system session");
                let _ = crate::components::continuation_controller::take_approval_origins(&owning_id);
                continue;
            }
            // The person's approval resumes the turn: no earlier stop request
            // applies to it (a Stop pressed from here on does).
            crate::components::stream_manager::clear_turn_abort(&owning_id);
            // Indicate activity now, before the task runs, so the queue
            // drain reacting to the same tick sees the chat busy and waits.
            stream_manager
                .streaming_sessions
                .write()
                .insert(owning_id.clone());
            *stream_manager.stream_activity.write() += 1;
            spawn(async move {
                let mut session_state = session_state;
                let mcp_manager = mcp_manager;
                let mut tools_to_run = Vec::new();

                // Approval given: the fleet row stops waiting right away
                // (continuation would report too, but only after the tools run).
                if crate::fleet::bridge::enabled() {
                    let name = session_state
                        .peek()
                        .sessions
                        .get(&owning_id)
                        .map(|s| s.display_title())
                        .unwrap_or_default();
                    crate::fleet::bridge::report(
                        &owning_id,
                        &name,
                        crate::fleet::bridge::HobbesSignal::TurnStarted,
                    );
                }

                // 1. Identify tools that need to be run and capture profile context:
                // the tab's raw pin (resolved per call by resume_profile_in) and
                // its resolved home (profile_reach::ProfileScope) for built-ins.
                let (composio_profile, home_profile) = {
                    let state = session_state.read();
                    let pin = state.sessions.get(&owning_id).and_then(|s| s.composio_profile.clone());
                    let home = state.sessions.get(&owning_id).and_then(|s| {
                        crate::mcp::manager::profile_reach::ProfileScope::for_session(&settings.peek(), s)
                            .home_id()
                            .map(str::to_string)
                    });
                    (pin, home)
                };

                {
                    let state = session_state.read();
                    // Claim each call in the same write that collects it: two
                    // approvals landing for one session both scan for
                    // `Running` calls, and without a claim the second would
                    // re-execute calls the first is already running. `insert`
                    // returning false means someone else owns this one.
                    let mut claimed = claimed_tool_calls.write();
                    if let Some(session) = state.sessions.get(&owning_id) {
                        for msg in &session.messages {
                            if let crate::components::shared::MessageContent::ToolCall(tc) =
                                &msg.content
                            {
                                if tc.status == crate::components::shared::ToolCallStatus::Running
                                    && claimed.insert(msg.id)
                                {
                                    tools_to_run.push((msg.id, tc.clone()));
                                }
                            }
                        }
                    }
                }

                if tools_to_run.is_empty() {
                    // This could be a Skill continuation (no tools to run).
                    // Reset streaming state since we won't be executing any tools
                    stream_manager.streaming_sessions.write().remove(&owning_id);
                    *stream_manager.stream_activity.write() += 1;
                    // Clear this session's in-flight guard before re-triggering
                    continuation_controller.write().clear_in_flight(&owning_id);
                    if !crate::agent_time_runtime::continuation_blocked(
                        &planner_state.peek(),
                        &crate::agent_time_runtime::LEASED_CHATS.peek(),
                        &owning_id,
                    ) {
                        // A skill continuation: the approved skill's own
                        // origin (handed over by the approval), not whatever
                        // turn is newest in the session.
                        let origin = {
                            let state = session_state.peek();
                            no_tools_continuation_origin(&owning_id, state.sessions.get(&owning_id))
                        };
                        // The person's approval resumes the turn: no
                        // earlier stop request applies to it.
                        crate::components::stream_manager::clear_turn_abort(&owning_id);
                        continuation_controller
                            .write()
                            .trigger_continuation(owning_id.clone(), origin);
                    }
                    return;
                }

                // The resumed calls carry the origin of the turn that raised
                // them (stamped when minted); the continuation that follows
                // belongs to that turn too, whatever started in between.
                let resumed_origin = tools_resume_origin(
                    tools_to_run.iter().map(|(_, tc)| tc),
                    &owning_id,
                );
                if let Some(session) = session_state.write().sessions.get_mut(&owning_id) {
                    session.turn_origin = resumed_origin;
                }

                // 2. Execute tools
                for (msg_id, tool_call) in tools_to_run {
                    // The step's clock starts when the approved call actually
                    // runs, not when the prompt was raised — `created_at` is what
                    // the activity stream measures a step's offset and duration
                    // from, and the wait for a human is not work the tool did.
                    // `restamp_message` clamps to the neighbouring messages, so a
                    // prompt answered out of order can't reshuffle the vec.
                    {
                        let mut state = session_state.write();
                        if let Some(session) = state.sessions.get_mut(&owning_id) {
                            session.restamp_message(&msg_id, chrono::Utc::now());
                        }
                    }
                    let args_json: serde_json::Value = serde_json::from_str(&tool_call.arguments)
                        .unwrap_or(serde_json::Value::Null);

                    // Built-in tools run before MCP dispatch, through the same
                    // dispatcher the streaming path uses so the two can't drift
                    // apart (see components::builtin_tools).
                    let builtin_ctx = crate::components::builtin_tools::BuiltinToolCtx {
                        session_state,
                        settings,
                        skill_registry,
                        permission_manager,
                        mcp_context: mcp_context_signal,
                        planner: planner_state,
                        chat_command,
                    };
                    // Agent time and the Heartbeat: the same scope gates as
                    // the streaming path, with the user's approval in hand
                    // (an approved outside effect runs; Deny, no intent, or
                    // an ended run refuse).
                    let builtin = match crate::components::builtin_tools::scope_gates(
                        builtin_ctx,
                        &tool_call,
                        &args_json,
                        &owning_id,
                        true,
                    ) {
                        crate::components::builtin_tools::AgentTimeGate::Refuse(message) => {
                            Some(crate::components::builtin_tools::BuiltinOutcome {
                                status: crate::components::shared::ToolCallStatus::Error,
                                response: message,
                                persist: true,
                            })
                        }
                        _ => {
                            crate::components::builtin_tools::dispatch_builtin_tool(
                                builtin_ctx,
                                &tool_call,
                                &args_json,
                                &owning_id,
                                home_profile.as_ref(),
                                // Only approved calls are `Running` here (see step 1):
                                // the Approve click already satisfied the skill gate.
                                true,
                            )
                            .await
                        }
                    };

                    let (status, response_str, persist) = match builtin {
                        Some(outcome) => (outcome.status, outcome.response, outcome.persist),
                        None => {
                            // Normal MCP tool dispatch
                            let manager = mcp_manager.read().clone();
                            // Approval resume rebuilds the session context —
                            // the approving chat owns the tool call. Built
                            // for every tool (trust gate + decision log).
                            let session_ctx = {
                                let state = session_state.peek();
                                state.sessions.get(&owning_id).map(|s| {
                                    crate::mcp::terminal_client::TerminalCtx {
                                        session_id: owning_id.clone(),
                                        cwd: crate::mcp::terminal_client::resolve_session_cwd(
                                            s,
                                            &planner_state.peek(),
                                            &settings.peek(),
                                        ),
                                        project_id: s.project_id.clone(),
                                    }
                                })
                            };
                            // A call routed to another reachable profile runs
                            // there, not in the tab's home profile.
                            let call_profile = {
                                let settings_read = settings.peek();
                                let locked = session_state
                                    .peek()
                                    .sessions
                                    .get(&owning_id)
                                    .is_none_or(|s| s.profile_locked);
                                crate::mcp::manager::profile_reach::resume_profile_in(
                                    &settings_read,
                                    &owning_id,
                                    composio_profile.as_deref(),
                                    locked,
                                    &tool_call,
                                )
                            };
                            // Connect only another company's client (not home's).
                            let routed = matches!(&call_profile, Ok(Some(p)) if home_profile.as_deref() != Some(p.as_str()));
                            let result_receiver = match call_profile {
                                // Its profile is gone: refuse, never re-route.
                                Err(e) => Err(e),
                                Ok(call_profile) => {
                                    let mut args_json = args_json;
                                    crate::mcp::manager::profile_reach::strip_profile_arg(&tool_call.tool_name, &mut args_json);
                                    let ensured = match (&call_profile, routed) {
                                        (Some(pid), true) => {
                                            let settings_snapshot = settings.peek().clone();
                                            manager
                                                .ensure_native_client_for_profile(pid, &settings_snapshot)
                                                .await
                                                .map_err(|e| format!("Couldn't connect that profile's Composio account, so this wasn't run: {e}"))
                                        }
                                        _ => Ok(()),
                                    };
                                    match ensured {
                                        Err(e) => Err(e),
                                        Ok(()) => {
                                            manager
                                                .use_mcp_tool(
                                                    &tool_call.server_name,
                                                    &tool_call.tool_name,
                                                    args_json,
                                                    true,
                                                    call_profile.clone(),
                                                    session_ctx,
                                                )
                                                .await
                                        }
                                    }
                                }
                            };

                            let (s, r, _) = match result_receiver {
                                Ok(receiver) => {
                                    crate::mcp::manager::McpManager::process_tool_output(receiver)
                                        .await
                                }
                                Err(e) => {
                                    (crate::components::shared::ToolCallStatus::Error, e, false)
                                }
                            };
                            (s, r, false)
                        }
                    };

                    // Update session state with result
                    {
                        let mut state = session_state.write();

                        // Update message status
                        let mut result_snapshot: Option<crate::components::chat::Message> = None;
                        if let Some(msg) = state.get_message_mut_in_session(&owning_id, &msg_id) {
                            if let crate::components::shared::MessageContent::ToolCall(tc) =
                                &mut msg.content
                            {
                                tc.status = status;
                                tc.response = response_str.clone();
                                tc.completed_at = Some(chrono::Utc::now());
                                result_snapshot = Some(msg.clone());
                            }
                        }
                        if let Some(message) = result_snapshot {
                            log_event(&owning_id, SessionEvent::ToolResult { message });
                        }

                        // Add to the OWNING session's history for context
                        let record = crate::components::shared::ToolCallRecord {
                            call: tool_call.clone(),
                            result: crate::components::shared::ToolResult {
                                status,
                                response: response_str,
                            },
                            profile_color: {
                                let settings_read = settings.read();
                                crate::components::shared::resolve_profile_color(
                                    tool_call.profile_id.as_ref().or(home_profile.as_ref()),
                                    &settings_read,
                                )
                            },
                        };
                        if let Some(session) = state.sessions.get_mut(&owning_id) {
                            session.tool_call_history.push(record);
                        }
                    }
                    // Result written — the call is no longer in flight.
                    claimed_tool_calls.write().remove(&msg_id);

                    // Built-ins that mutate durable session state (scratchpad,
                    // skills, timers) must survive a restart; pagination is
                    // turn-local and skips the write.
                    if persist {
                        crate::session::SessionState::save_async(&session_state.read(), None);
                    }
                }

                // 3. Trigger continuation to send results back to LLM —
                // unless agent time ended in this chat meanwhile.
                if crate::agent_time_runtime::continuation_blocked(
                    &planner_state.peek(),
                    &crate::agent_time_runtime::LEASED_CHATS.peek(),
                    &owning_id,
                ) {
                    tracing::info!(session_id = %owning_id, "Continuation skipped: agent time has ended in this chat.");
                    stream_manager.streaming_sessions.write().remove(&owning_id);
                    *stream_manager.stream_activity.write() += 1;
                    return;
                }
                // Stopped while the approved calls ran (the resume cleared any
                // earlier stop request when it started): the results stay, the
                // turn ends here.
                if crate::components::stream_manager::take_turn_abort(&owning_id) {
                    tracing::info!(session_id = %owning_id, "Continuation skipped: the turn was stopped.");
                    stream_manager.streaming_sessions.write().remove(&owning_id);
                    *stream_manager.stream_activity.write() += 1;
                    crate::components::chat_queue::request_drain();
                    return;
                }
                continuation_controller
                    .write()
                    .trigger_continuation(owning_id.clone(), resumed_origin);
            });
        }
    });

    // Reusable closure for sending a message
    let send_prompt_to_llm = {
        move |prompt_data: crate::llm::LlmPrompt,
              mcp_context: Option<crate::mcp::manager::McpContext>,
              hobbes_message_id: Uuid,
              session_id: String,
              origin: crate::session::TurnOrigin| {
            spawn(async move {
                tracing::debug!(session_id = %session_id, "Stream lock ACQUIRED.");

                let (tx, mut rx) = mpsc::unbounded_channel::<()>();

                let on_complete = {
                    let mut continuation_controller = continuation_controller;
                    let session_id_for_cleanup = session_id.clone();
                    move || {
                        // Clear the session-scoped continuation guard so the next
                        // trigger_continuation() for THIS session can proceed.
                        continuation_controller
                            .write()
                            .clear_in_flight(&session_id_for_cleanup);
                        let _ = tx.send(());
                    }
                };

                stream_manager.start_stream(
                    hobbes_message_id,
                    session_id.clone(),
                    prompt_data,
                    on_complete,
                    mcp_context,
                    {
                        let state = session_state.read();
                        state
                            .sessions
                            .get(&session_id)
                            .and_then(|s| s.composio_profile.clone())
                    },
                    origin,
                );

                rx.recv().await;
                tracing::debug!(message_id = %hobbes_message_id, "Stream completion signal RECEIVED.");

                tracing::debug!(session_id = %session_id, "Stream lock RELEASED.");
            });
        }
    };

    // `target_id` is explicit: a queued message can drain into a BACKGROUND
    // session, so the send path must never infer its target from the active tab.
    let send_message = std::rc::Rc::new(
        move |(user_message, attachments, target_id): (String, Vec<Attachment>, String)| {
            // Who this turn belongs to: what the queue drain resolved for a
            // queued message, else the person (a typed send). Taken first,
            // synchronously, so it can't outlive this send.
            let turn_origin = crate::components::chat_queue::take_turn_origin(&target_id);
            // Whether nobody is present for it (the flow guard's view).
            let turn_absent = crate::components::chat_queue::take_pending_absent(&target_id);
            // An archived system session is read-only (session_rotation).
            if crate::system_sessions::is_archive(&target_id) {
                tracing::warn!(session_id = %target_id, "send refused: archived system session");
                return;
            }
            // A new turn: a stop aimed at an earlier one must not end it.
            crate::components::stream_manager::clear_turn_abort(&target_id);
            crate::components::chat_queue::set_turn_absent(&target_id, turn_absent);
            spawn({
                let mut session_state = session_state;
                let settings = settings;
                let send_prompt_to_llm = send_prompt_to_llm;
                let permission_manager = permission_manager;
                let mut stream_update_trigger = stream_update_trigger;
                let mut has_new_comments = has_new_comments;

                async move {
                    let settings_read = settings.read().clone();

                    // Reset the AI turn count every time the user sends a message,
                    // and record who started this turn: every tool call it
                    // mints is stamped with it (stream_manager), and the scope
                    // gates read that stamp on both tool-call paths.
                    if let Some(session) = session_state.write().sessions.get_mut(&target_id) {
                        session.reset_turn_count();
                        session.turn_origin = turn_origin;
                    }
                    // Fix the turn's Composio profile: every round of it (and
                    // its continuations) runs there (profile_reach::begin_turn).
                    if let Some(session) = session_state.peek().sessions.get(&target_id) {
                        crate::mcp::manager::profile_reach::begin_turn(&settings_read, session);
                    }
                    // The user has the floor: a relay no longer started this turn.
                    crate::todo::relay::clear_turn_origin(&target_id);

                    // Clear the target session's tool call history to ensure a
                    // fresh start for the new turn (never other tabs').
                    if let Some(session) = session_state.write().sessions.get_mut(&target_id) {
                        session.tool_call_history.clear();
                    }

                    // Check if the last message was the turn limit warning.
                    let last_message_was_warning = session_state
                        .read()
                        .sessions
                        .get(&target_id)
                        .and_then(|s| s.messages.last())
                        .is_some_and(|m| {
                            if let MessageContent::Text { content: text, .. } = &m.content {
                                text.starts_with("Pardon, I have reached the 'Max Turn Limit'")
                            } else {
                                false
                            }
                        });

                    if last_message_was_warning {
                        if let Some(session) = session_state.write().sessions.get_mut(&target_id) {
                            session.reset_turn_count();
                        }
                    }

                    if user_message.trim().is_empty() && attachments.is_empty() {
                        if has_new_comments.read().contains(&target_id) {
                            has_new_comments.write().remove(&target_id);
                            let hobbes_message_id = Uuid::new_v4();
                            {
                                let mut state = session_state.write();
                                if let Some(session) = state.sessions.get_mut(&target_id) {
                                    session.messages.push(Message {
                                        id: hobbes_message_id,
                                        author: "Hobbes".to_string(),
                                        content: MessageContent::Text {
                                            content: "".to_string(),
                                            thought_signature: None,
                                            thought_summary: None,
                                            signature_provider: None,
                                        },
                                        attachments: Vec::new(),
                                        comments: Vec::new(),
                                        created_at: chrono::Utc::now(),
                                        usage: None,
                                    });
                                }
                            }
                            // Scroll to bottom immediately for comment-only sends
                            stream_update_trigger += 1;

                            let fresh_mcp_context =
                                fetch_fresh_mcp_context(target_id.clone(), settings_read.clone())
                                    .await;

                            // The tab the person is working in, for the
                            // Hobbes session; its title's company is carried
                            // here, once per turn (current_tab::turn_line).
                            let current_tab_line = crate::current_tab::turn_line(session_state, &settings_read, planner_state, &target_id);
                            let (prompt_data, pages, history_anchor, ledger_entries) = {
                                let state = session_state.read();
                                if let Some(session) = state.sessions.get(&target_id) {
                                    let builder = PromptBuilder::new(session, &settings_read)
                                        .with_current_tab(current_tab_line)
                                        .with_agent_time_tools(crate::components::builtin_tools::agent_time_tool_visible(&planner_state.peek(), &target_id))
                                        .with_heartbeat_events(heartbeat_briefing_events(&target_id, session.turn_origin.is_unattended()))
                                        .with_planner_today(
                                            crate::todo::handlers::planner_today_context(
                                                &planner_state.read(),
                                                &settings_read,
                                                chrono::Local::now().date_naive(),
                                            ),
                                        );
                                    let result = builder.build_prompt("".to_string());
                                    (
                                        result.prompt,
                                        result.pages_to_store,
                                        result.history_anchor,
                                        result.ledger_entries,
                                    )
                                } else {
                                    return;
                                }
                            };
                            // Store paginated pages in a separate write scope (clean borrow separation)
                            if !pages.is_empty() {
                                session_state.write().store_pages(pages);
                            }
                            // Persist a moved history trim anchor the same way, so the next build
                            // starts from the same cut (keeps the prompt-cache prefix stable).
                            if session_state
                                .read()
                                .history_anchor_changed(&target_id, history_anchor)
                            {
                                session_state
                                    .write()
                                    .set_history_anchor(&target_id, history_anchor);
                            }
                            // Persist the turn context ledger entries the build created (boundary
                            // updates, the request tail, a trim snapshot) so later builds replay
                            // them unchanged.
                            if !ledger_entries.is_empty() {
                                session_state
                                    .write()
                                    .append_ledger_entries(&target_id, ledger_entries);
                            }

                            let mcp_context = if fresh_mcp_context.servers.is_empty() {
                                None
                            } else {
                                Some(fresh_mcp_context)
                            };
                            send_prompt_to_llm(
                                prompt_data,
                                mcp_context,
                                hobbes_message_id,
                                target_id.clone(),
                                turn_origin,
                            );
                        }
                        return;
                    }

                    has_new_comments.write().remove(&target_id);

                    let turn_count = session_state
                        .read()
                        .sessions
                        .get(&target_id)
                        .map(|s| s.current_ai_turn_count)
                        .unwrap_or(0);
                    if permission_manager
                        .read()
                        .is_turn_limit_reached_for(turn_count)
                    {
                        let user_msg = Message {
                            id: Uuid::new_v4(),
                            author: "User".to_string(),
                            content: MessageContent::Text {
                                content: user_message.clone(),
                                thought_signature: None,
                                thought_summary: None,
                                signature_provider: None,
                            },
                            attachments,
                            comments: Vec::new(),
                            created_at: chrono::Utc::now(),
                            usage: None,
                        };
                        let warning_msg = Message {
                            id: Uuid::new_v4(),
                            author: "Hobbes".to_string(),
                            content: MessageContent::Text { content: format!("Pardon, I have reached the 'Max Turn Limit' currently set to {} in settings and need permission to continue.", settings_read.permission_settings.max_ai_turns), thought_signature: None, thought_summary: None, signature_provider: None },
                            attachments: Vec::new(),
                            comments: Vec::new(),
                            created_at: chrono::Utc::now(),
                            usage: None,
                        };
                        {
                            let mut state = session_state.write();
                            if let Some(session) = state.sessions.get_mut(&target_id) {
                                session.messages.push(user_msg.clone());
                                session.messages.push(warning_msg.clone());
                            }
                        }
                        crate::session_events::log_events(
                            &target_id,
                            vec![
                                SessionEvent::UserMessage { message: user_msg },
                                SessionEvent::AssistantMessage {
                                    message: warning_msg,
                                },
                            ],
                        );
                        return;
                    }

                    let hobbes_message_id = Uuid::new_v4();
                    {
                        let user_msg = Message {
                            id: Uuid::new_v4(),
                            author: "User".to_string(),
                            content: MessageContent::Text {
                                content: user_message.clone(),
                                thought_signature: None,
                                thought_summary: None,
                                signature_provider: None,
                            },
                            attachments,
                            comments: Vec::new(),
                            created_at: chrono::Utc::now(),
                            usage: None,
                        };
                        {
                            let mut state = session_state.write();
                            if let Some(session) = state.sessions.get_mut(&target_id) {
                                session.messages.push(user_msg.clone());
                                // Streaming placeholder — finalized (and journaled)
                                // by stream_manager at end of turn.
                                session.messages.push(Message {
                                    id: hobbes_message_id,
                                    author: "Hobbes".to_string(),
                                    content: MessageContent::Text {
                                        content: "".to_string(),
                                        thought_signature: None,
                                        thought_summary: None,
                                        signature_provider: None,
                                    },
                                    attachments: Vec::new(),
                                    comments: Vec::new(),
                                    created_at: chrono::Utc::now(),
                                    usage: None,
                                });
                            }
                        }
                        log_event(&target_id, SessionEvent::UserMessage { message: user_msg });
                    }
                    // Scroll to bottom immediately so the new messages are visible
                    // without waiting for the first streaming chunk.
                    user_just_sent.set(true);
                    stream_update_trigger += 1;

                    let fresh_mcp_context =
                        fetch_fresh_mcp_context(target_id.clone(), settings_read.clone()).await;

                    // Preserve conversation summary across the send
                    {
                        let conversation_summary = session_state
                            .read()
                            .sessions
                            .get(&target_id)
                            .map(|s| s.active_context.conversation_summary.clone())
                            .unwrap_or_default();
                        let mut state = session_state.write();
                        if let Some(session) = state.sessions.get_mut(&target_id) {
                            session.active_context.conversation_summary = conversation_summary;
                        }
                    }

                    let (prompt_data, pages, history_anchor, ledger_entries) = {
                        // The user message was pushed onto the session above
                        // (with its attachments), so linearisation already
                        // includes it. Passing it again would send it twice.
                        let user_prompt = String::new();
                        // The tab the person is working in, for the Hobbes
                        // session; its title's company is carried here, once
                        // per turn (current_tab::turn_line).
                        let current_tab_line = crate::current_tab::turn_line(session_state, &settings_read, planner_state, &target_id);
                        let state = session_state.read();
                        if let Some(session) = state.sessions.get(&target_id) {
                            let builder = PromptBuilder::new(session, &settings_read)
                                .with_current_tab(current_tab_line)
                                .with_agent_time_tools(crate::components::builtin_tools::agent_time_tool_visible(&planner_state.peek(), &target_id))
                                .with_heartbeat_events(heartbeat_briefing_events(&target_id, session.turn_origin.is_unattended()))
                                .with_planner_today(crate::todo::handlers::planner_today_context(
                                    &planner_state.read(),
                                    &settings_read,
                                    chrono::Local::now().date_naive(),
                                ));
                            let result = builder.build_prompt(user_prompt);
                            (
                                result.prompt,
                                result.pages_to_store,
                                result.history_anchor,
                                result.ledger_entries,
                            )
                        } else {
                            tracing::error!("No active session found when building prompt");
                            return;
                        }
                    };
                    // Store paginated pages in a separate write scope (clean borrow separation)
                    if !pages.is_empty() {
                        session_state.write().store_pages(pages);
                    }
                    // Persist a moved history trim anchor the same way, so the next build
                    // starts from the same cut (keeps the prompt-cache prefix stable).
                    if session_state
                        .read()
                        .history_anchor_changed(&target_id, history_anchor)
                    {
                        session_state
                            .write()
                            .set_history_anchor(&target_id, history_anchor);
                    }
                    // Persist the turn context ledger entries the build created (boundary
                    // updates, the request tail, a trim snapshot) so later builds replay
                    // them unchanged.
                    if !ledger_entries.is_empty() {
                        session_state
                            .write()
                            .append_ledger_entries(&target_id, ledger_entries);
                    }

                    crate::session::SessionState::save_async(&session_state.read(), None);

                    let mcp_context = if fresh_mcp_context.servers.is_empty() {
                        None
                    } else {
                        Some(fresh_mcp_context)
                    };
                    send_prompt_to_llm(
                        prompt_data,
                        mcp_context,
                        hobbes_message_id,
                        target_id.clone(),
                        turn_origin,
                    );
                }
            });
        },
    );

    let cancel_message = move || {
        let session_id = current_target_id.read().clone();
        if let Some(msg_id) = stream_manager.active_message_for_session(&session_id) {
            stream_manager.cancel_stream(&msg_id, &session_id);
        } else if stream_manager.turn_in_flight(&session_id) || stream_manager.is_session_streaming(&session_id) {
            // The gap between tool rounds (a continuation building its next
            // prompt, or approved calls running): no stream to cancel, so ask
            // the turn not to start another round.
            crate::components::stream_manager::request_turn_abort(&session_id);
        }
    };

    let continue_prompt_flow = {
        Rc::new(move |target_id: String, origin: crate::session::TurnOrigin| {
            tracing::debug!(
                "continue_prompt_flow callback INVOKED for session '{}'",
                target_id
            );
            spawn(async move {
                tracing::debug!(session_id = %target_id, "continue_prompt_flow task SPAWNED.");
                // Released on any early exit; handed to the stream below.
                let in_flight = crate::components::continuation_controller::InFlightGuard::new(
                    continuation_controller,
                    target_id.clone(),
                );
                // A stop asked for between rounds (voice VOICE_CANCEL_BRAIN):
                // no next round. Dropping the guard ends the turn.
                if crate::components::stream_manager::take_turn_abort(&target_id) {
                    tracing::info!(session_id = %target_id, "Continuation skipped: the turn was stopped.");
                    end_stopped_continuation(stream_manager, &target_id);
                    return;
                }
                let mut session_state = session_state;
                let settings = settings.read().clone();

                let hobbes_message_id = Uuid::new_v4();
                {
                    let mut state = session_state.write();
                    if let Some(session) = state.sessions.get_mut(&target_id) {
                        // The turn this round continues (carried with it).
                        session.turn_origin = origin;
                        session.messages.push(Message {
                            id: hobbes_message_id,
                            author: "Hobbes".to_string(),
                            content: MessageContent::Text {
                                content: "".to_string(),
                                thought_signature: None,
                                thought_summary: None,
                                signature_provider: None,
                            },
                            attachments: Vec::new(),
                            comments: Vec::new(),
                            created_at: chrono::Utc::now(),
                            usage: None,
                        });
                    }
                }
                // Scroll to bottom immediately for continuation messages
                stream_update_trigger += 1;

                let fresh_mcp_context =
                    fetch_fresh_mcp_context(target_id.clone(), settings.clone()).await;

                let (prompt_data, pages, history_anchor, ledger_entries) = {
                    let state = session_state.read();
                    if let Some(session) = state.sessions.get(&target_id) {
                        // Mid-turn rounds write no ledger entries; the line is
                        // passed for a faithful build, and carries nothing.
                        let current_tab_line = crate::current_tab::context_line(
                            &target_id,
                            &state,
                            &settings,
                            &planner_state.peek().projects,
                        );
                        let builder = PromptBuilder::new(session, &settings)
                            .with_current_tab(current_tab_line)
                            .with_agent_time_tools(crate::components::builtin_tools::agent_time_tool_visible(&planner_state.peek(), &target_id))
                            .with_heartbeat_events(heartbeat_briefing_events(&target_id, session.turn_origin.is_unattended()))
                            .with_planner_today(crate::todo::handlers::planner_today_context(
                                &planner_state.read(),
                                &settings,
                                chrono::Local::now().date_naive(),
                            ),
                        );
                        let result = builder.build_prompt("".to_string());
                        (
                            result.prompt,
                            result.pages_to_store,
                            result.history_anchor,
                            result.ledger_entries,
                        )
                    } else {
                        tracing::error!(
                            "Active session lost during continuation flow - aborting prompt build"
                        );
                        // Clean up stale streaming entry if session was deleted mid-execution
                        if stream_manager
                            .streaming_sessions
                            .read()
                            .contains(&target_id)
                        {
                            stream_manager.streaming_sessions.write().remove(&target_id);
                            *stream_manager.stream_activity.write() += 1;
                        }
                        return;
                    }
                };
                // Store paginated pages in a separate write scope (clean borrow separation)
                if !pages.is_empty() {
                    session_state.write().store_pages(pages);
                }
                // Persist a moved history trim anchor the same way, so the next build
                // starts from the same cut (keeps the prompt-cache prefix stable).
                if session_state
                    .read()
                    .history_anchor_changed(&target_id, history_anchor)
                {
                    session_state
                        .write()
                        .set_history_anchor(&target_id, history_anchor);
                }
                // Persist the turn context ledger entries the build created (boundary
                // updates, the request tail, a trim snapshot) so later builds replay
                // them unchanged.
                if !ledger_entries.is_empty() {
                    session_state
                        .write()
                        .append_ledger_entries(&target_id, ledger_entries);
                }

                crate::session::SessionState::save_async(&session_state.read(), None);

                // Stopped while this round's prompt was built: drop the
                // empty placeholder and end the turn here.
                if crate::components::stream_manager::take_turn_abort(&target_id) {
                    tracing::info!(session_id = %target_id, "Continuation dropped before streaming: the turn was stopped.");
                    session_state.write().remove_message_in_session(&target_id, &hobbes_message_id);
                    end_stopped_continuation(stream_manager, &target_id);
                    return;
                }

                let mcp_context = if fresh_mcp_context.servers.is_empty() {
                    None
                } else {
                    Some(fresh_mcp_context)
                };
                tracing::debug!("Sending continuation prompt to LLM.");
                in_flight.hand_off();
                send_prompt_to_llm(
                    prompt_data,
                    mcp_context,
                    hobbes_message_id,
                    target_id.clone(),
                    origin,
                );
            });
        })
    };

    use_effect(move || {
        continuation_controller
            .write()
            .register_callback(continue_prompt_flow.clone());
    });

    let root_classes =
        "relative flex flex-col bg-app text-fg rounded-lg shadow-2xl h-full w-full flex-1 min-h-0";

    let restore_message_to_draft = move |message_id: Uuid| {
        let mut local_cmd = chat_command;
        let (text_content, msg_attachments) = {
            let state = session_state.read();
            state
                .sessions
                .get(&*current_target_id.read())
                .and_then(|s| s.messages.iter().find(|m| m.id == message_id))
                .map(|msg| {
                    (
                        msg.content.get_text_content().unwrap_or_default(),
                        msg.attachments.clone(),
                    )
                })
                .unwrap_or_default()
        };
        local_cmd.set(Some(super::chat_input::ChatCommand::RestoreToDraft(
            text_content,
            msg_attachments,
        )));
    };

    // Delete a message and everything after it. Journal-complete sessions
    // rewind by replay (RewoundTo + project); pre-journal sessions take the
    // legacy in-place path. Shared by delete and Esc's interrupt.
    let mut rewind_from = move |message_id: Uuid| {
        let mut trigger = stream_update_trigger;
        let message_id_str = message_id.to_string();
        let active_session_id = current_target_id.read().clone();
        // An archived system session is read-only (rewind, delete, Esc).
        if crate::system_sessions::is_archive(&active_session_id) {
            return;
        }
        {
            let mut state = session_state.write();
            crate::session_events::rewind_session_state(
                &mut state,
                &active_session_id,
                &message_id_str,
            );
        }
        trigger.set(trigger() + 1);
        crate::session::SessionState::save_async(&session_state.read(), None);
    };

    let delete_message = move |message_id: Uuid| {
        if crate::system_sessions::is_archive(&current_target_id.read()) {
            return;
        }
        let confirm = settings.read().confirm_on_message_edit;
        if confirm {
            if let Some(index) = session_state
                .read()
                .sessions
                .get(&*current_target_id.read())
                .and_then(|s| s.messages.iter().position(|m| m.id == message_id))
            {
                let session_len = session_state
                    .read()
                    .sessions
                    .get(&*current_target_id.read())
                    .map(|s| s.messages.len())
                    .unwrap_or(0);
                let count = session_len - index;
                delete_message_count.set(count);
                pending_delete_message_id.set(Some(message_id.to_string()));
                show_delete_confirm_modal.set(true);
            }
        } else {
            restore_message_to_draft(message_id);
            rewind_from(message_id);
        }
    };

    // Inline edit — Save: mutate the message text in place and journal
    // MessageEdited. No rewind, no model turn; the projector applies the edit
    // by id, preserving attachments/comments/usage.
    let edit_message_save = move |(message_id, new_text): (Uuid, String)| {
        let session_id = current_target_id.read().clone();
        if crate::system_sessions::is_archive(&session_id) {
            return;
        }
        let mut applied = false;
        {
            let mut state = session_state.write();
            if let Some(session) = state.sessions.get_mut(&session_id) {
                if let Some(msg) = session.messages.iter_mut().find(|m| m.id == message_id) {
                    if let MessageContent::Text { content, .. } = &mut msg.content {
                        *content = new_text.clone();
                        applied = true;
                    }
                }
            }
        }
        if applied {
            log_event(
                &session_id,
                SessionEvent::MessageEdited {
                    message_id,
                    content: new_text,
                },
            );
            stream_update_trigger.set(stream_update_trigger() + 1);
            crate::session::SessionState::save_async(&session_state.read(), None);
        }
    };

    // Inline edit — Save & Resend: journal MessageEdited for provenance
    // (synchronously, so it lands before the rewind's RewoundTo row), rewind
    // to just before this message (same machinery as delete: replay for
    // journal-complete sessions, legacy in-place otherwise), then re-dispatch
    // the edited text through the normal send path so streaming, context, and
    // journaling all behave as a fresh send.
    let edit_message_resend = {
        let send_message = send_message.clone();
        move |(message_id, new_text): (Uuid, String)| {
            let session_id = current_target_id.read().clone();
            if crate::system_sessions::is_archive(&session_id) {
                return;
            }
            let attachments = session_state
                .read()
                .sessions
                .get(&session_id)
                .and_then(|s| s.messages.iter().find(|m| m.id == message_id))
                .map(|m| m.attachments.clone())
                .unwrap_or_default();
            crate::session_events::log_event_sync(
                &session_id,
                SessionEvent::MessageEdited {
                    message_id,
                    content: new_text.clone(),
                },
            );
            {
                let mut state = session_state.write();
                crate::session_events::rewind_session_state(
                    &mut state,
                    &session_id,
                    &message_id.to_string(),
                );
            }
            stream_update_trigger.set(stream_update_trigger() + 1);
            crate::session::SessionState::save_async(&session_state.read(), None);
            send_message((new_text, attachments, session_id));
        }
    };

    // Fork-from-message: copy the journal up to this message's first event
    // (inclusive) into a new session and open it as a tab. Only offered for
    // journal-complete sessions — pre-journal history refuses gracefully.
    let fork_save_error = consume_context::<crate::components::shared::SaveErrorContext>().0;
    let fork_from_message = move |message_id: Uuid| {
        let mut fork_save_error = fork_save_error;
        let session_id = current_target_id.read().clone();
        let anchor =
            crate::session_store::first_event_seq_for_message(&session_id, &message_id.to_string());
        let Some(at_seq) = anchor.filter(|&s| s > 0) else {
            fork_save_error.set(Some(
                "This message predates the session journal — fork unavailable.".to_string(),
            ));
            return;
        };
        let result = session_state
            .write()
            .fork_session(&session_id, Some(at_seq));
        match result {
            Ok(new_id) => {
                crate::session::SessionState::save_async(&session_state.read(), None);
                chat_command.set(Some(super::chat_input::ChatCommand::SwitchToSession(
                    new_id,
                )));
            }
            Err(e) => {
                tracing::warn!("fork_from_message failed: {e}");
                fork_save_error.set(Some(e));
            }
        }
    };

    // Optimization Routing
    #[derive(Clone, Copy, PartialEq)]
    enum OptimizationTarget {
        Session,
        NewChatModal,
    }
    let mut optimization_target = use_signal(|| OptimizationTarget::Session);

    // Forget Modal Logic
    let on_forget_apply = move |(new_context, summary): (ActiveContext, String)| {
        // An archived system session is read-only (session_rotation).
        if crate::system_sessions::is_archive(&current_target_id.read()) {
            return;
        }
        let routing_target = *optimization_target.read();
        match routing_target {
            OptimizationTarget::Session => {
                let notice_msg = Message {
                    id: Uuid::new_v4(),
                    author: "Hobbes".to_string(),
                    content: MessageContent::Text {
                        content: format!("✨ **Memory Optimized**\n\n{}", summary),
                        thought_signature: None,
                        thought_summary: None,
                        signature_provider: None,
                    },
                    attachments: Vec::new(),
                    comments: Vec::new(),
                    created_at: chrono::Utc::now(),
                    usage: None,
                };
                {
                    let mut state = session_state.write();
                    if let Some(session) = state.sessions.get_mut(&*current_target_id.read()) {
                        session.active_context = new_context;
                        session.memory_optimization_summary = Some(summary.clone());

                        // Insert Internal Turn Message
                        session.messages.push(notice_msg.clone());
                    }
                }
                // MemoryOptimized journals only the summary: the wholesale
                // active_context replacement is deliberately NOT replayed —
                // mcp_tools/tools/extra are reactively rebuilt (P-001 sync,
                // ToolCallSummarizer), so the summary is the durable outcome.
                crate::session_events::log_events(
                    &current_target_id.read().clone(),
                    vec![
                        SessionEvent::MemoryOptimized {
                            summary: summary.clone(),
                        },
                        SessionEvent::AssistantMessage {
                            message: notice_msg,
                        },
                    ],
                );
                crate::session::SessionState::save_async(&session_state.read(), None);
                // Force refresh messagelist
                stream_update_trigger.set(stream_update_trigger() + 1);
            }
            OptimizationTarget::NewChatModal => {
                // Update the New Chat Modal's initial context signal
                // This triggers the use_effect in NewChatMemoryModal to update the JSON editor

                // CRITICAL: The new_context coming back might be stripped of tools (because we stripped them before sending to optimization).
                // We must preserve the tools from the *existing* modal_initial_context.
                let mut preserved_context = new_context;
                let current_modal_context = modal_initial_context.read();

                if preserved_context.mcp_tools.is_none() {
                    preserved_context.mcp_tools = current_modal_context.mcp_tools.clone();
                }
                if preserved_context.tools.is_none() {
                    preserved_context.tools = current_modal_context.tools.clone();
                }

                drop(current_modal_context); // Release verification read lock before write
                modal_initial_context.set(preserved_context);
                modal_optimization_summary.set(Some(summary));
            }
        }
        show_forget_memory_modal.set(false);
    };

    // Mirrors the active session's streaming state. A `use_signal` (not a
    // `Signal::new` inside `rsx!`) so ChatInput sees one stable signal.
    let mut is_sending = use_signal(|| false);
    use_effect(move || {
        // Belt-and-braces: re-run when stream_activity bumps. Real subscription is is_session_streaming.
        let _ = stream_manager.stream_activity.read();
        // The whole turn, not only its streams: in the gap between tool
        // rounds a send queues, so the input shows Queue + Stop there too.
        // (`turn_in_flight_sessions` subscribes to every part of it.)
        let sid = current_target_id.read().clone();
        let streaming = stream_manager.is_session_streaming(&sid)
            || stream_manager.turn_in_flight_sessions().contains(&sid);
        if *is_sending.peek() != streaming {
            is_sending.set(streaming);
        }
    });

    let session_guard = session.read();

    // Context window of the active session's connector, when it's small enough to
    // degrade tool-calling. Hobbes is a tool harness — with a small window the
    // system prompt + tool definitions crowd out tool results and the model loops.
    let small_ctx_window: Option<usize> = session_guard
        .as_ref()
        .and_then(|sess| {
            let s = settings.read();
            let instance = s.connector_for_session(sess)?;
            let model = s.chat_model_for_session(sess);
            s.resolve_context_window_for_connector(instance, &model)
        })
        .filter(|&w| w < crate::llm::config::RECOMMENDED_MIN_CONTEXT_TOKENS);
    let rec_min_ctx = crate::llm::config::RECOMMENDED_MIN_CONTEXT_TOKENS;

    if session_guard.is_some() {
        rsx! {

            div {
                class: "{root_classes}",
                onmounted: move |cx| container_element.set(Some(cx.data())),
                if let Some(tokens) = small_ctx_window {
                    if !ctx_window_warning_dismissed() {
                        div {
                            class: "flex items-start gap-2 mx-3 mt-2 p-2 rounded border border-yellow-600/40 bg-yellow-500/5",
                            span { class: "text-yellow-500 shrink-0 text-sm", "⚠️" }
                            p { class: "flex-grow text-xs text-yellow-200",
                                "This connector's context window is small ({tokens} tokens). Hobbes relies on tools, and system prompt + tool definitions alone use ~5–7K tokens — under {rec_min_ctx} tokens the model may loop or drop tool results. Consider a connector with a larger context window."
                            }
                            button {
                                class: "shrink-0 text-yellow-500/60 hover:text-yellow-300 text-xs",
                                onclick: move |_| ctx_window_warning_dismissed.set(true),
                                "✕"
                            }
                        }
                    }
                }
                MessageList {
                    stream_update_trigger: stream_update_trigger,
                    show_scroll_button: show_scroll_button,
                    on_delete: delete_message,
                    on_fork: fork_from_message,
                    on_edit_save: edit_message_save,
                    on_edit_resend: edit_message_resend,
                    on_comment: move |_| {
                        let sid = current_target_id.read().clone();
                        has_new_comments.write().insert(sid);
                    },
                    on_stop: move |_| cancel_message(),
                },
                ChatInput {
                    is_sending: is_sending,
                    has_new_comments: has_new_comments,
                    has_pending_approvals: has_pending_approvals,
                    on_send: {
                        let send_message = send_message.clone();
                        move |(msg, attachments, target)| send_message((msg, attachments, target))
                    },
                    on_cancel: move |_| cancel_message(),
                    on_rewind: rewind_from,
                    on_interaction: on_interaction,
                    on_new_chat_with_memory: move |_| {
                        if let Some(session) = session_state.read().sessions.get(&*current_target_id.read()) {
                            modal_initial_context.set(session.active_context.clone());
                            modal_source_session.set(Some(session.id.clone()));
                            show_new_chat_memory_modal.set(true);
                        }
                    },
                }

                NewChatMemoryModal {
                    is_visible: show_new_chat_memory_modal,
                    initial_context: modal_initial_context.read().clone(),
                    optimization_summary: modal_optimization_summary,
                    on_start_chat: move |new_context: ActiveContext| {
                         // The copied summary may hold any company's data the
                         // old tab read: the new tab inherits those sources,
                         // so the cross-company hold still sees them there.
                         let sources = {
                             let state = session_state.peek();
                             modal_source_session
                                 .peek()
                                 .as_ref()
                                 .and_then(|id| state.sessions.get(id))
                                 .map(|old| crate::mcp::manager::profile_reach::inherited_sources(&settings.peek(), old))
                                 .unwrap_or_default()
                         };
                         // Create new session with memory
                         let new_session_id = session_state.write().create_session(settings.peek().get_active_profile().map(|p| p.id.clone()));
                         // Update context of the new session
                         let payload = session_state.write().sessions.get_mut(&new_session_id).map(|session| {
                             session.active_context = new_context;
                             session.summary_sources = sources;
                             crate::session::summary_payload(&session.active_context.conversation_summary, &session.summary_sources)
                         });
                         // Journal the seeded summary with its sources, and save.
                         if let Some(summary) = payload {
                             log_event(&new_session_id, SessionEvent::SummaryComputed { summary });
                             crate::session::SessionState::save_async(&session_state.read(), None);
                         }
                         // Open the new session in a tab via the command bus
                         chat_command.set(Some(super::chat_input::ChatCommand::SwitchToSession(new_session_id)));
                         show_new_chat_memory_modal.set(false);
                         modal_optimization_summary.set(None); // Clear summary on close
                    },
                    on_optimize_memory: move |current_context: ActiveContext| {
                        optimization_target.set(OptimizationTarget::NewChatModal);
                        forget_modal_context.set(current_context);
                        let confirm = settings.read().confirm_forget_memory;
                        if confirm {
                            show_forget_confirm_modal.set(true);
                        } else {
                            show_forget_memory_modal.set(true);
                        }
                    },
                    on_cancel: move |_| {
                        show_new_chat_memory_modal.set(false);
                        modal_optimization_summary.set(None); // Clear summary on close
                    },
                }

                ForgetMemoryModal {
                    is_visible: show_forget_memory_modal,
                    current_context: forget_modal_context.read().clone(),
                    on_apply: on_forget_apply,
                    on_cancel: move |_| show_forget_memory_modal.set(false),
                }

                ConfirmDeleteModal {
                    is_visible: show_delete_confirm_modal,
                    title: "Edit Message",
                    message: format!("This will remove this message and the {} messages that follow, and restore the content to your input box for editing.", delete_message_count().saturating_sub(1)),
                    confirm_button_text: "Edit",
                    show_dont_ask_again: true,
                    on_confirm: move |dont_ask_again: bool| {
                        if dont_ask_again {
                            settings.write().confirm_on_message_edit = false;
                        }
                        if let Some(id) = pending_delete_message_id.read().as_ref() {
                            if let Ok(uuid) = uuid::Uuid::parse_str(id) {
                                restore_message_to_draft(uuid);
                            }

                            let active_session_id = current_target_id.read().clone();
                            {
                                let mut state = session_state.write();
                                crate::session_events::rewind_session_state(
                                    &mut state,
                                    &active_session_id,
                                    id,
                                );
                            }
                            stream_update_trigger.set(stream_update_trigger() + 1);
                            crate::session::SessionState::save_async(&session_state.read(), None);
                        }
                        show_delete_confirm_modal.set(false);
                        pending_delete_message_id.set(None);
                    },
                    on_cancel: move |_| {
                        show_delete_confirm_modal.set(false);
                        pending_delete_message_id.set(None);
                    }
                }

                ConfirmDeleteModal {
                    is_visible: show_forget_confirm_modal,
                    title: "Optimize Memory",
                    message: "This will use AI to rewrite your conversation context based on your instructions. The original context will be replaced. Continue?".to_string(),
                    confirm_button_text: "Continue",
                    show_dont_ask_again: true,
                    on_confirm: move |dont_ask_again: bool| {
                        if dont_ask_again {
                            settings.write().confirm_forget_memory = false;
                        }
                        show_forget_confirm_modal.set(false);
                        show_forget_memory_modal.set(true);
                    },
                    on_cancel: move |_| {
                        show_forget_confirm_modal.set(false);
                    }
                }
            }
        }
    } else {
        rsx! {
            div { class: "flex-1 flex items-center justify-center text-fg-muted", "Synchronizing..." }
        }
    }
}

#[component]
pub fn CodeBlock(code: String, lang: String) -> Element {
    let mut copied = use_signal(|| false);

    let code_to_copy = code.clone();
    let copy_onclick = move |_| {
        let code_to_copy = code_to_copy.clone();
        spawn(async move {
            match copy_to_clipboard(&code_to_copy) {
                Ok(_) => {
                    copied.set(true);
                    sleep(Duration::from_secs(2)).await;
                    copied.set(false);
                }
                Err(e) => {
                    // Log the error, but don't crash the app.
                    // The error is already logged inside the function,
                    // but we could add more context here if needed.
                    tracing::error!("CodeBlock copy failed from component: {}", e);
                }
            }
        });
    };

    // ⚠️  DO NOT WRAP THIS IN `use_memo` ⚠️
    //
    // `code` and `lang` are plain `String` props, not Signals. In Dioxus 0.6
    // `use_memo` only re-runs when a captured *Signal* changes — a memo over a
    // String prop captures it by value on first render and never recomputes,
    // even though the component re-renders with a longer `code` on every
    // streaming chunk. The visible symptom is a code block whose highlighted
    // content (and rendered height) freezes at the first chunk and only
    // corrects after a remount (e.g. switching tabs). Compute inline so the
    // highlight tracks the streaming `code`. See the matching warning in
    // markdown_renderer.rs.
    let highlighted_html = {
        let syntax = SYNTAX_SET
            .find_syntax_by_token(&lang)
            .unwrap_or_else(|| SYNTAX_SET.find_syntax_plain_text());
        let mut h = HighlightLines::new(syntax, &THEME);
        let mut html = String::new();
        for line in code.lines() {
            let regions = h.highlight_line(line, &SYNTAX_SET).unwrap();
            let html_line =
                styled_line_to_highlighted_html(&regions, IncludeBackground::No).unwrap();
            html.push_str(&html_line);
            html.push('\n');
        }
        if html.ends_with('\n') {
            html.pop();
        }
        html
    };

    rsx! {
        div {
            class: "code-block-wrapper relative bg-section rounded-lg my-2 overflow-hidden min-w-0",
            button {
                class: "absolute top-2 right-2 p-1.5 rounded text-fg-muted hover:bg-card hover:text-fg transition-colors z-10",
                onclick: move |evt| {
                    evt.stop_propagation();
                    copy_onclick(evt);
                },
                if *copied.read() {
                    Icon {
                        width: 16,
                        height: 16,
                        icon: fi_icons::FiCheck
                    }
                } else {
                    Icon {
                        width: 16,
                        height: 16,
                        icon: fi_icons::FiClipboard
                    }
                }
            }
            pre {
                class: "w-full p-4 text-sm whitespace-pre-wrap break-all overflow-x-auto min-w-0",
                code {
                    class: "language-{lang}",
                    dangerous_inner_html: "{highlighted_html}"
                }
            }
        }
    }
}

// Sub-component for styling individual messages
use crate::components::selection_toolbar::SelectionToolbar;

#[derive(PartialEq, Clone, Copy)]
enum SelectionMode {
    None,
    Toolbar,
    CommentInput,
    CommentEdit,
}

#[derive(Clone, Default)]
struct SelectionState {
    text: String,
    markdown: String,
    top: f64,
    left: f64,
}

/// Whether a Hobbes bubble should copy its text from `session_state` (P-016).
///
/// Only a bubble that is actively draining the live stream channel skips the
/// mirror — it already receives every chunk. Everyone else mirrors, and that
/// includes the moment the turn stops generating: the stream task writes the
/// final chunks and clears the generating flag without yielding in between,
/// so `generating == false` is exactly when the last sync must happen.
fn should_mirror_session_text(owns_channel: bool, _generating: bool) -> bool {
    // `_generating` deliberately does not gate the result — see the doc above.
    !owns_channel
}

#[component]
pub fn MessageBubble(
    message: Message,
    on_content_update: EventHandler<()>,
    on_selection: EventHandler<(String, f64, f64)>,
    on_delete: EventHandler<()>,
    #[props(default)] on_fork: EventHandler<()>,
    #[props(default)] on_edit_save: EventHandler<String>,
    #[props(default)] on_edit_resend: EventHandler<String>,
    on_comment: EventHandler<()>,
    /// Whether the caption carries its time; the list drops it when the
    /// previous caption shares this author and minute.
    #[props(default = true)]
    show_time: bool,
) -> Element {
    let is_user = message.author == "User";

    // Get necessary contexts
    let _settings = consume_context::<Signal<Settings>>();
    let stream_manager = consume_context::<StreamManagerContext>();
    let mut session_state = consume_context::<Signal<crate::session::SessionState>>();
    let DraftContext(chat_input_draft) = consume_context::<DraftContext>();
    let save_error = consume_context::<crate::components::shared::SaveErrorContext>().0;

    let _is_thinking = false;
    let mut thought_signature: Option<String> = None;
    let mut thought_summary: Option<String> = None;

    if let MessageContent::Text {
        thought_signature: ts,
        thought_summary: tsum,
        ..
    } = &message.content
    {
        if stream_manager.is_generating(&message.id) {
            // is_thinking = true;
        }
        thought_signature = ts.clone();
        thought_summary = tsum.clone();
    }

    match &message.content {
        MessageContent::Text {
            content: text_content,
            ..
        } => {
            let mut content = use_signal(|| text_content.clone());
            let mut local_thought_summary = use_signal(|| thought_summary.clone());
            let mut copied = use_signal(|| false);
            // True when THIS bubble consumed the live stream channel (it was mounted
            // when the stream started). A bubble re-mounted mid-stream (tab switch away
            // and back) never owns the channel — `take_stream` is single-consumer — and
            // instead mirrors accumulated text from session_state (see effects below).
            let mut owns_channel = use_signal(|| false);

            // Token usage display settings - consume BEFORE signal initialization
            let ui_state = consume_context::<Signal<crate::settings::UiState>>();

            // Initialize toggle states from UiState defaults (not hardcoded)
            let mut show_thinking = use_signal(|| ui_state.read().default_tool_thought_open);
            let mut show_usage = use_signal(|| false); // No default setting yet

            let display_mode = ui_state.read().token_display_mode.clone();
            let usage_data = message.usage.clone();

            // User bubbles: an @-mention fleet expansion stays in the stored
            // text (the model saw it; history is honest) but renders as a
            // collapsed disclosure instead of cluttering the bubble.
            let fleet_ref = use_memo(move || {
                if is_user {
                    crate::fleet::mention::split_expansion(&content())
                        .map(|(m, b)| (m.to_string(), b.to_string()))
                } else {
                    None
                }
            });
            let mut show_fleet_ref = use_signal(|| false);

            // Inline edit state (user-authored text messages only)
            let mut editing = use_signal(|| false);
            let mut edit_draft = use_signal(String::new);
            let SessionIdContext(bubble_session_id) = use_context::<SessionIdContext>();

            // Inline comment state
            let mut selection_mode = use_signal(|| SelectionMode::None);
            let mut selection_data = use_signal(SelectionState::default);
            let mut editing_comment_id = use_signal(|| None::<String>);
            let mut is_mouse_over_toolbar = use_signal(|| false);
            // Comment draft lives here (not in the popover) so it survives popover
            // remounts and can be checked before discarding unsaved text.
            let mut comment_draft = use_signal(String::new);
            let mut comment_draft_original = use_signal(String::new);
            let mut show_discard_comment_confirm = use_signal(|| false);

            // State tracking for "Thinking" vs "Generating"
            let is_streaming = stream_manager.is_generating(&message.id);
            let has_content = stream_manager.has_generated_content(&message.id);

            // Setup eval for text selection
            let message_id_str = message.id.to_string();

            use_effect(move || {
                let message_id_clone = message_id_str.clone();
                spawn(async move {
                    let mut eval = document::eval(&format!(
                        r#"
                        // Markdown reconstruction: walk DOM nodes and rebuild markdown from HTML tags
                        function reconstructMarkdown(range) {{
                            const fragment = range.cloneContents();
                            return walkNode(fragment);
                        }}
                        
                        function walkNode(node) {{
                            // Text nodes: return content directly
                            if (node.nodeType === Node.TEXT_NODE) {{
                                return node.textContent || '';
                            }}
                            
                            // Element nodes: wrap children based on tag
                            const tag = node.tagName?.toLowerCase();
                            const children = Array.from(node.childNodes).map(walkNode).join('');
                            
                            switch (tag) {{
                                case 'strong':
                                case 'b':
                                    return `**${{children}}**`;
                                case 'em':
                                case 'i':
                                    return `*${{children}}*`;
                                case 'code':
                                    return `\`${{children}}\``;
                                case 'a':
                                    return `[${{children}}](${{node.href || ''}})`;
                                case 'h1': return `# ${{children}}\n`;
                                case 'h2': return `## ${{children}}\n`;
                                case 'h3': return `### ${{children}}\n`;
                                case 'h4': return `#### ${{children}}\n`;
                                case 'h5': return `##### ${{children}}\n`;
                                case 'h6': return `###### ${{children}}\n`;
                                case 'li': return `- ${{children}}\n`;
                                case 'p': return `${{children}}\n\n`;
                                case 'br': return '\n';
                                default:
                                    return children;
                            }}
                        }}
                        
                        const bubble = document.getElementById('message-bubble-{}');
                        if (bubble) {{
                            bubble.addEventListener('mouseup', (e) => {{
                                const selection = window.getSelection();
                                if (!selection.isCollapsed && bubble.contains(selection.anchorNode)) {{
                                    const range = selection.getRangeAt(0);
                                    const rect = range.getBoundingClientRect();
                                    const text = selection.toString();
                                    const markdown = reconstructMarkdown(range);
                                    
                                    // Smart positioning: PREFER BELOW, then above
                                    const popoverHeight = 160; // Approx height including padding
                                    const viewportHeight = window.innerHeight;
                                    const spaceBelow = viewportHeight - rect.bottom;
                                    const wouldOverflowBottom = spaceBelow < popoverHeight + 20;
                                    
                                    let top;
                                    if (wouldOverflowBottom) {{
                                        // Position above
                                        top = rect.top + window.scrollY - popoverHeight - 8;
                                    }} else {{
                                        // Position below
                                        top = rect.bottom + window.scrollY + 8;
                                    }}

                                    dioxus.send({{ 
                                        text: text,
                                        markdown: markdown,
                                        top: top, 
                                        left: rect.left + window.scrollX, 
                                        hide: false 
                                    }});
                                }}
                            }});
                        }}

                        // Global listener to hide toolbar when selection is cleared or user clicks out
                        document.addEventListener('selectionchange', () => {{
                            const selection = window.getSelection();
                            if (selection.isCollapsed) {{
                                dioxus.send({{ text: "", markdown: "", top: 0, left: 0, hide: true }});
                            }}
                        }});

                        document.addEventListener('mousedown', (e) => {{
                            const selection = window.getSelection();
                            const toolbar = document.getElementById('selection-toolbar');
                            if (bubble && !bubble.contains(e.target) && (!toolbar || !toolbar.contains(e.target))) {{
                                dioxus.send({{ text: "", markdown: "", top: 0, left: 0, hide: true }});
                            }}
                        }});
                    "#,
                        message_id_clone
                    ));

                    while let Ok(msg) = eval.recv().await {
                        if let Ok(data) = serde_json::from_value::<SelectionData>(msg) {
                            if data.hide {
                                if !*is_mouse_over_toolbar.read()
                                    && *selection_mode.read() == SelectionMode::Toolbar
                                {
                                    selection_mode.set(SelectionMode::None);
                                }
                            } else if !data.text.trim().is_empty() {
                                selection_data.set(SelectionState {
                                    text: data.text.clone(),
                                    markdown: data.markdown.clone(),
                                    top: data.top,
                                    left: data.left,
                                });
                                selection_mode.set(SelectionMode::Toolbar);
                            }
                        }
                    }
                });
            });

            // This effect runs once when the component is created.
            // If it's a streaming Hobbes message, it takes the stream and updates its local state.
            use_effect(move || {
                let _stream_activity = stream_manager.stream_activity;
                // Only a bubble that mounts EMPTY may claim the channel. A live
                // activity block absorbs the empty placeholder, so this bubble
                // first mounts once prose is already in session_state — draining
                // the channel from the top would then duplicate that text. Such a
                // late mount falls through to the session_state mirror effect
                // below, exactly like a bubble re-mounted after a tab switch.
                let mounted_empty = content.peek().trim().is_empty();
                if !is_user && mounted_empty && stream_manager.is_streaming(&message.id) {
                    // We mounted while the live channel is still available, so we're the
                    // consumer. Claim ownership synchronously (before the async take) so the
                    // session_state-mirror effect never fights this channel loop.
                    owns_channel.set(true);
                    spawn(async move {
                        if let Some(mut rx) = stream_manager.take_stream(&message.id) {
                            while let Some(stream_msg) = rx.recv().await {
                                if let StreamMessage::Text {
                                    content: chunk,
                                    thought_summary: summary_chunk,
                                    ..
                                } = stream_msg
                                {
                                    if !chunk.is_empty() {
                                        content.write().push_str(&chunk);
                                    }
                                    if let Some(summary) = summary_chunk {
                                        let mut current = local_thought_summary.write();
                                        if let Some(curr_str) = &mut *current {
                                            curr_str.push_str(&summary);
                                        } else {
                                            *current = Some(summary);
                                        }
                                    }
                                    on_content_update.call(());
                                }
                            }
                        }
                        // Channel drained (or never available): hand the bubble back
                        // to the session_state mirror so it reconciles against the
                        // persisted text once the turn ends (P-016).
                        owns_channel.set(false);
                    });
                }
            });

            // Live mirror for a bubble re-mounted mid-stream (tab switched away and
            // back). The single-consumer channel was already taken by the original
            // mount, so this bubble can't reattach to it — but the stream task writes
            // the full accumulated text into session_state on every chunk. Reading
            // session_state here subscribes this effect to those per-chunk writes, so
            // the output keeps painting live instead of freezing at the mount snapshot.
            //
            // It also runs the END-OF-TURN reconcile, for every Hobbes bubble. The
            // stream task can drain its last buffered chunks and finish the turn
            // without yielding, so this effect may never observe the final chunk
            // while the turn is still generating. Bailing out once generating ended
            // froze the bubble short of the persisted text (P-016) — so finishing
            // is a reason to sync, never a reason to skip.
            use_effect(move || {
                let _ = stream_manager.stream_activity.read();
                // Reactive read: when the owner's channel loop ends it clears this
                // flag, which re-runs the effect to reconcile.
                let owns = owns_channel();
                let state = session_state.read();
                let sid = bubble_session_id.peek().clone();
                let generating = stream_manager.is_generating(&message.id);
                if is_user || !should_mirror_session_text(owns, generating) {
                    return;
                }
                let find = |m: &&Message| m.id == message.id;
                let persisted = state
                    .sessions
                    .get(&sid)
                    .and_then(|s| s.messages.iter().find(find))
                    .or_else(|| state.sessions.values().flat_map(|s| s.messages.iter()).find(find));
                if let Some(MessageContent::Text {
                    content: latest,
                    thought_summary: latest_summary,
                    ..
                }) = persisted.map(|m| &m.content)
                {
                    let mut changed = false;
                    if *content.peek() != *latest {
                        content.set(latest.clone());
                        changed = true;
                    }
                    if *local_thought_summary.peek() != *latest_summary {
                        local_thought_summary.set(latest_summary.clone());
                        changed = true;
                    }
                    if changed {
                        on_content_update.call(());
                    }
                }
            });

            let is_thinking = is_streaming && !has_content;
            // Editing is disabled while this session streams: a Save would race
            // the in-flight turn's journal batch, and a Save & Resend would
            // rewind under an active stream. (Delete has no such guard today —
            // it restores to draft — so the guard lives here, on both actions.)
            let session_streaming = stream_manager.is_session_streaming(&bubble_session_id.read());

            let bubble_classes = if is_thinking {
                "bg-transparent border border-dashed border-faint animate-pulse self-start mr-auto"
            } else if is_user {
                "bg-bubble-user text-white self-end ml-auto"
            } else {
                "bg-card text-fg self-start mr-auto"
            };
            let container_classes = if is_user {
                "flex justify-end"
            } else {
                "flex justify-start"
            };
            let _button_position_classes = if is_user {
                "absolute bottom-[-10px] left-[-10px]"
            } else {
                "absolute bottom-[-10px] right-[-10px]"
            };

            // Anchored on the bubble's outer edge and growing toward the open
            // side of the window, so a short bubble's controls never run off
            // the window (your messages sit right, Hobbes' left).
            let controls_position_class = if is_user {
                "bottom-[-25px] right-0"
            } else {
                "bottom-[-25px] left-0"
            };

            // AI bubbles leave room for the hover controls hanging off the
            // right edge; the 90% cap only kicks in on wide windows.
            let wrapper_width_class = if is_user {
                "max-w-full"
            } else {
                "max-w-[calc(100%-2.5rem)] lg:max-w-[90%]"
            };

            rsx! {
            div {
                class: "{container_classes} w-full",
                div {
                    class: "flex flex-col {wrapper_width_class} min-w-0 group",
                    div {
                        id: "message-bubble-{message.id}",
                        class: "relative rounded-2xl {bubble_classes} max-w-full",
                        div {
                            class: "px-4 py-3 text-sm leading-relaxed break-words",
                            if is_thinking {
                                div {
                                    class: "flex flex-col space-y-2",
                                    button {
                                        class: "flex items-center space-x-2 text-fg-muted text-sm py-1 hover:text-fg transition-colors focus:outline-none cursor-pointer",
                                        onclick: move |_| show_thinking.toggle(),
                                        if *show_thinking.read() {
                                            Icon { width: 14, height: 14, icon: fi_icons::FiChevronDown }
                                        } else {
                                            Icon { width: 14, height: 14, icon: fi_icons::FiChevronRight }
                                        }
                                        div { class: "flex items-center space-x-1 ml-1",
                                             div { class: "w-1.5 h-1.5 bg-current rounded-full animate-bounce [animation-delay:-0.3s]" }
                                             div { class: "w-1.5 h-1.5 bg-current rounded-full animate-bounce [animation-delay:-0.15s]" }
                                             div { class: "w-1.5 h-1.5 bg-current rounded-full animate-bounce" }
                                        }
                                        span {
                                            class: "ml-2 font-medium",
                                            if local_thought_summary.read().as_ref().is_none_or(|s| s.is_empty()) {
                                                "Considering..."
                                            } else {
                                                "Thinking..."
                                            }
                                        }
                                    }
                                    if *show_thinking.read() {
                                        div {
                                            class: "pl-6 text-sm text-fg-muted",
                                            if let Some(summary) = local_thought_summary.read().as_ref() {
                                                 ThinkingMarkdownRenderer { content: summary.clone(), compact: false }
                                            }
                                        }
                                    }
                                }
                            } else if *editing.read() {
                                // Inline edit mode: textarea prefilled with the
                                // current text, Save / Save & Resend / Cancel.
                                div {
                                    class: "flex flex-col gap-2 w-full min-w-[280px]",
                                    textarea {
                                        class: "w-full bg-black/20 text-white text-sm leading-relaxed rounded-lg border border-white/30 focus:border-white/60 focus:outline-none p-2 resize-y",
                                        rows: "{edit_draft.read().lines().count().clamp(3, 12)}",
                                        value: "{edit_draft}",
                                        autofocus: true,
                                        oninput: move |e| edit_draft.set(e.value()),
                                        onkeydown: move |e| {
                                            if e.key() == Key::Escape {
                                                editing.set(false);
                                            } else if e.key() == Key::Enter
                                                && (e.modifiers().contains(Modifiers::SUPER)
                                                    || e.modifiers().contains(Modifiers::CONTROL))
                                            {
                                                let new_text = edit_draft.peek().trim().to_string();
                                                if !new_text.is_empty() && !session_streaming {
                                                    editing.set(false);
                                                    on_edit_resend.call(new_text);
                                                }
                                            }
                                        },
                                    }
                                    div {
                                        class: "flex items-center justify-end gap-2",
                                        button {
                                            class: "px-2 py-1 text-xs rounded-md text-white/70 hover:text-white transition-colors",
                                            onclick: move |_| editing.set(false),
                                            "Cancel"
                                        }
                                        button {
                                            class: "px-2 py-1 text-xs rounded-md bg-white/15 hover:bg-white/25 text-white transition-colors disabled:opacity-40 disabled:cursor-not-allowed",
                                            disabled: session_streaming,
                                            title: "Save the edit in place (no model turn)",
                                            onclick: move |_| {
                                                let new_text = edit_draft.peek().trim().to_string();
                                                if new_text.is_empty() {
                                                    return;
                                                }
                                                content.set(new_text.clone());
                                                editing.set(false);
                                                on_edit_save.call(new_text);
                                            },
                                            "Save"
                                        }
                                        button {
                                            class: "px-2 py-1 text-xs rounded-md bg-white/15 hover:bg-white/25 text-white transition-colors disabled:opacity-40 disabled:cursor-not-allowed",
                                            disabled: session_streaming,
                                            title: "Rewind to this point and resend the edited message (⌘⏎)",
                                            onclick: move |_| {
                                                let new_text = edit_draft.peek().trim().to_string();
                                                if new_text.is_empty() {
                                                    return;
                                                }
                                                editing.set(false);
                                                on_edit_resend.call(new_text);
                                            },
                                            "Save & Resend"
                                        }
                                    }
                                }
                            } else {
                                MarkdownRenderer {
                                    id: Some(message.id),
                                    content: match fleet_ref() {
                                        Some((main, _)) => main,
                                        None => content(),
                                    },
                                    comments: message.comments.clone(),
                                    pending_highlight: if *selection_mode.read() == SelectionMode::CommentInput {
                                        Some(selection_data.read().text.clone())
                                    } else {
                                        None
                                    },
                                    on_comment_edit: {
                                        let message_comments = message.comments.clone();
                                        move |(comment_id, top, left): (String, f64, f64)| {
                                            // Find the comment to get its current text
                                            if let Some(comment) = message_comments.iter().find(|c| c.id == comment_id) {
                                                comment_draft.set(comment.comment.clone());
                                                comment_draft_original.set(comment.comment.clone());
                                                editing_comment_id.set(Some(comment_id));
                                                selection_data.set(SelectionState { text: comment.text_selection.clone(), markdown: comment.text_selection.clone(), top, left });
                                                selection_mode.set(SelectionMode::CommentEdit);
                                            }
                                        }
                                    },
                                    on_comment_delete: {
                                        // This loop and `session_id` are not defined in this scope.
                                        // Assuming this is a placeholder for a larger refactor,
                                        // and the intent is to replace the closure's content.
                                        // The original `message_id` is captured by the outer scope.
                                        let message_id = message.id; // Re-capture message_id from the outer scope
                                        move |comment_id: String| {
                                            // An archived system session is read-only.
                                            if crate::system_sessions::is_archive(&session_state.peek().active_session_id) { return; }
                                            // Delete the comment from session state
                                            let mut state = session_state.write();
                                            let session_id = state.active_session_id.clone();
                                            if let Some(msg) = state.get_message_mut(&message_id) {
                                                msg.comments.retain(|c| c.id != comment_id);
                                            }
                                            drop(state);
                                            log_event(
                                                &session_id,
                                                SessionEvent::CommentRemoved {
                                                    message_id: message_id.to_string(),
                                                    comment_id,
                                                },
                                            );
                                            crate::session::SessionState::save_signal(&session_state, Some(save_error));
                                        }
                                    }
                                }

                                // Collapsed fleet-status attachment (from an
                                // @-mention expansion): pop open to review.
                                if let Some((_, block)) = fleet_ref() {
                                    button {
                                        class: "mt-1 flex items-center gap-1 text-xs opacity-70 hover:opacity-100 transition-opacity select-none",
                                        onclick: move |evt| {
                                            evt.stop_propagation();
                                            let v = !*show_fleet_ref.peek();
                                            show_fleet_ref.set(v);
                                        },
                                        span { if *show_fleet_ref.read() { "▾" } else { "▸" } }
                                        span { "fleet status attached…" }
                                    }
                                    if *show_fleet_ref.read() {
                                        pre {
                                            class: "mt-1 rounded bg-black/20 p-2 text-xs whitespace-pre-wrap break-words",
                                            "{block}"
                                        }
                                    }
                                }

                                if content().starts_with("[Hobbes encountered a persistent error")
                                    || content().starts_with("⚠️ **Tool Not Available")
                                    || content().starts_with("⚠️ **Tool Connection Issue")
                                    || content().starts_with("⚠️ **Tool Call Error") {
                                    QuickFix {
                                        suggestions: vec![
                                            "Please try a different approach without using that tool.".to_string(),
                                            "Can you retry with the correct tool name?".to_string(),
                                            "Please continue without tools and answer from your knowledge.".to_string(),
                                        ],
                                        on_select: move |suggestion: String| {
                                            crate::components::shared::set_chat_draft(
                                                chat_input_draft,
                                                suggestion,
                                                None,
                                                true,
                                            );
                                        }
                                    }
                                }
                                if !message.attachments.is_empty() {
                                    div {
                                        class: "flex flex-col space-y-2 mt-2",
                                        for attachment in &message.attachments {
                                            {
                                                // Security: Sanitize mime_type to prevent XSS via attribute injection
                                                let safe_mime = if attachment.mime_type.chars().all(|c| c.is_alphanumeric() || c == '/' || c == '-' || c == '+' || c == '.') {
                                                    &attachment.mime_type
                                                } else {
                                                    "application/octet-stream"
                                                };

                                                rsx! {
                                                    img {
                                                        src: format!("data:{};base64,{}", safe_mime, attachment.data),
                                                        class: "w-20 h-20 object-cover rounded-lg hover:opacity-80 transition-opacity cursor-pointer border border-faint",
                                                        alt: attachment.file_name.clone(),
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if *selection_mode.read() == SelectionMode::Toolbar {
                            SelectionToolbar {
                                position_top: selection_data.read().top,
                                position_left: selection_data.read().left,
                                on_mouseenter: move |_| is_mouse_over_toolbar.set(true),
                                on_mouseleave: move |_| is_mouse_over_toolbar.set(false),
                                on_copy: move |_| {
                                    // Use reconstructed markdown for copy to preserve formatting
                                    let markdown = selection_data.read().markdown.clone();
                                    spawn(async move {
                                        // Security: Use serde_json::to_string to safely escape the string for JS
                                        let json_text = serde_json::to_string(&markdown).unwrap_or_else(|_| "null".to_string());
                                        let mut eval = document::eval(&format!("navigator.clipboard.writeText({});", json_text));
                                        let _: Result<serde_json::Value, _> = eval.recv().await;
                                    });
                                    selection_mode.set(SelectionMode::None);
                                },
                                on_comment: move |_| {
                                    comment_draft.set(String::new());
                                    comment_draft_original.set(String::new());
                                    selection_mode.set(SelectionMode::CommentInput);
                                    on_selection.call((selection_data.read().text.clone(), selection_data.read().top, selection_data.read().left));
                                }
                            }
                        }

                        if *selection_mode.read() == SelectionMode::CommentInput {
                            crate::components::inline_comment_popover::InlineCommentPopover {
                                position_top: selection_data.read().top,
                                position_left: selection_data.read().left,
                                draft: comment_draft,
                                on_save: move |comment_text: String| {
                                    // An archived system session is read-only.
                                    if crate::system_sessions::is_archive(&session_state.peek().active_session_id) { return; }
                                    let text = selection_data.read().text.clone();
                                    let new_comment = Comment {
                                        id: Uuid::new_v4().to_string(),
                                        text_selection: text,
                                        start_offset: 0, // Not used in this version
                                        end_offset: 0,   // Not used in this version
                                        comment: comment_text,
                                    };

                                    // Update session state
                                    let mut state = session_state.write();
                                    let session_id = state.active_session_id.clone();
                                    if let Some(msg) = state.get_message_mut(&message.id) {
                                        msg.comments.push(new_comment.clone());
                                    }
                                    drop(state);
                                    log_event(
                                        &session_id,
                                        SessionEvent::CommentAdded {
                                            message_id: message.id.to_string(),
                                            comment: new_comment,
                                        },
                                    );
                                    crate::session::SessionState::save_signal(&session_state, Some(save_error));

                                    on_comment.call(());

                                    comment_draft.set(String::new());
                                    selection_mode.set(SelectionMode::None);
                                },
                                on_cancel: move |_| {
                                    if comment_draft.peek().trim() != comment_draft_original.peek().trim() {
                                        show_discard_comment_confirm.set(true);
                                    } else {
                                        selection_mode.set(SelectionMode::None);
                                    }
                                }
                            }
                        }

                        if *selection_mode.read() == SelectionMode::CommentEdit {
                            crate::components::inline_comment_popover::InlineCommentPopover {
                                position_top: selection_data.read().top,
                                position_left: selection_data.read().left,
                                draft: comment_draft,
                                on_save: move |new_comment_text: String| {
                                    // An archived system session is read-only.
                                    if crate::system_sessions::is_archive(&session_state.peek().active_session_id) { return; }
                                    if let Some(comment_id) = editing_comment_id.read().clone() {
                                        // Update the comment in session state
                                        let mut state = session_state.write();
                                        let session_id = state.active_session_id.clone();
                                        let mut updated_comment: Option<Comment> = None;
                                        if let Some(msg) = state.get_message_mut(&message.id) {
                                            if let Some(comment) = msg.comments.iter_mut().find(|c| c.id == comment_id) {
                                                comment.comment = new_comment_text;
                                                updated_comment = Some(comment.clone());
                                            }
                                        }
                                        drop(state);
                                        // Edits journal as CommentAdded — the projector
                                        // upserts by comment id.
                                        if let Some(comment) = updated_comment {
                                            log_event(
                                                &session_id,
                                                SessionEvent::CommentAdded {
                                                    message_id: message.id.to_string(),
                                                    comment,
                                                },
                                            );
                                        }
                                        crate::session::SessionState::save_signal(&session_state, Some(save_error));
                                    }
                                    comment_draft.set(String::new());
                                    editing_comment_id.set(None);
                                    selection_mode.set(SelectionMode::None);
                                },
                                on_cancel: move |_| {
                                    if comment_draft.peek().trim() != comment_draft_original.peek().trim() {
                                        show_discard_comment_confirm.set(true);
                                    } else {
                                        editing_comment_id.set(None);
                                        selection_mode.set(SelectionMode::None);
                                    }
                                }
                            }
                        }

                        if *show_discard_comment_confirm.read() {
                            crate::components::confirm_delete_modal::ConfirmDeleteModal {
                                is_visible: show_discard_comment_confirm,
                                title: "Discard comment?".to_string(),
                                message: "You have unsaved changes. Discard them?".to_string(),
                                confirm_button_text: "Discard".to_string(),
                                show_dont_ask_again: false,
                                on_confirm: move |_| {
                                    show_discard_comment_confirm.set(false);
                                    comment_draft.set(String::new());
                                    comment_draft_original.set(String::new());
                                    editing_comment_id.set(None);
                                    selection_mode.set(SelectionMode::None);
                                },
                                on_cancel: move |_| {
                                    show_discard_comment_confirm.set(false);
                                }
                            }
                        }

                        if !is_thinking {
                            div {
                                class: "absolute {controls_position_class} opacity-0 group-hover:opacity-100 transition-opacity flex items-center space-x-2 bg-card rounded-lg p-1 shadow-lg border border-faint z-10",
                                button {
                                    class: "p-1.5 text-fg-muted hover:text-fg rounded transition-colors",
                                    onclick: move |_| {
                                        let raw_markdown = message.content.get_text_content().unwrap_or_default();
                                        spawn(async move {
                                            if copy_to_clipboard(&raw_markdown).is_ok() {
                                                // The copy_to_clipboard function now handles the OS-level interaction.
                                            } else {
                                                tracing::error!("Failed to copy raw markdown to clipboard.");
                                            }
                                            copied.set(true);
                                            sleep(std::time::Duration::from_secs(2)).await;
                                            copied.set(false);
                                        });
                                    },
                                    title: "Copy message",
                                    if *copied.read() {
                                        Icon { width: 14, height: 14, icon: fi_icons::FiCheck }
                                    } else {
                                        Icon { width: 14, height: 14, icon: fi_icons::FiCopy }
                                    }
                                }

                                button {
                                    // Same guard as Edit: forking mid-stream would
                                    // snapshot a session the in-flight turn is still
                                    // appending to.
                                    class: "p-1.5 text-fg-muted hover:text-accent rounded transition-colors disabled:opacity-40 disabled:cursor-not-allowed",
                                    disabled: session_streaming,
                                    onclick: move |_| on_fork.call(()),
                                    title: "Fork from here",
                                    Icon { width: 14, height: 14, icon: fi_icons::FiGitBranch }
                                }

                                if is_user {
                                    // Inline edit (pencil): swap the bubble body to a
                                    // textarea. Disabled while this session streams.
                                    button {
                                        class: "p-1.5 text-fg-muted hover:text-accent rounded transition-colors disabled:opacity-40 disabled:cursor-not-allowed",
                                        disabled: session_streaming,
                                        onclick: move |_| {
                                            edit_draft.set(content.peek().clone());
                                            editing.set(true);
                                        },
                                        title: "Edit message",
                                        Icon { width: 14, height: 14, icon: fi_icons::FiEdit2 }
                                    }
                                    // Undo from here: restore this message to the
                                    // draft and rewind the session past it. Same
                                    // streaming guard as Edit — rewinding under an
                                    // in-flight turn leaves a ghost reply journaled
                                    // after the RewoundTo point.
                                    button {
                                        class: "p-1.5 text-fg-muted hover:text-accent rounded transition-colors disabled:opacity-40 disabled:cursor-not-allowed",
                                        disabled: session_streaming,
                                        onclick: move |_| on_delete.call(()),
                                        title: "Undo from here",
                                        Icon { width: 14, height: 14, icon: fi_icons::FiRotateCcw }
                                    }
                                }
                            }
                        }

                        // Two-column footer: Thinking Process (left) | Metering (right)
                        {
                            let has_thinking = !is_thinking && (local_thought_summary.read().is_some() || thought_signature.is_some());
                            let has_usage = usage_data.is_some() && display_mode != "none";

                            if has_thinking || has_usage {
                                rsx! {
                                    div {
                                        // Two-column layout with gap
                                        class: "mx-4 mb-2 flex justify-between items-start gap-4",

                                        // Left column: Thinking Process
                                        div {
                                            class: "flex flex-col",
                                            if has_thinking {
                                                button {
                                                    class: "flex items-center text-xs text-fg-muted hover:text-fg-muted focus:outline-none transition-colors",
                                                    onclick: move |_| {
                                                        let current = *show_thinking.read();
                                                        show_thinking.set(!current);
                                                    },
                                                    if *show_thinking.read() {
                                                        Icon {
                                                            width: 10,
                                                            height: 10,
                                                            icon: fi_icons::FiChevronDown,
                                                            class: "mr-1"
                                                        }
                                                    } else {
                                                        Icon {
                                                            width: 10,
                                                            height: 10,
                                                            icon: fi_icons::FiChevronRight,
                                                            class: "mr-1"
                                                        }
                                                    }
                                                    span { class: "opacity-70", "Thinking Process" }
                                                    if !*show_thinking.read() {
                                                        if let Some(summary) = local_thought_summary.read().as_ref().and_then(|s| extract_bold_blocks(s)) {
                                                            span { class: "ml-2 text-fg-muted truncate max-w-[200px]", "— {summary}" }
                                                        }
                                                    }
                                                }
                                                if *show_thinking.read() {
                                                    div {
                                                        class: "mt-2 p-3 bg-app rounded-lg text-xs text-fg-muted",
                                                        if let Some(summary) = local_thought_summary.read().as_ref() {
                                                            ThinkingMarkdownRenderer { content: summary.clone(), compact: false }
                                                        } else if let Some(sig) = &thought_signature {
                                                            div { class: "opacity-50 italic mb-1 font-mono whitespace-pre-wrap", "Encrypted Thought Signature:" }
                                                            span { class: "font-mono whitespace-pre-wrap", "{sig}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Right column: Token usage / Metering
                                        div {
                                            class: "flex flex-col items-end",
                                            if let Some(usage) = &usage_data {
                                                if display_mode != "none" {
                                                    button {
                                                        class: "flex items-center text-xs text-fg-muted hover:text-fg-muted focus:outline-none transition-colors",
                                                        onclick: move |_| {
                                                            let current = *show_usage.read();
                                                            show_usage.set(!current);
                                                        },
                                                        span {
                                                            class: "opacity-70 font-mono",
                                                            {
                                                                let tokens = usage.total_tokens;
                                                                let cost = usage.cost.unwrap_or(0.0);
                                                                match display_mode.as_str() {
                                                                    "tokens" => format!("{} tokens", tokens),
                                                                    "cost" => format!("${:.4}", cost),
                                                                    _ => format!("{} tokens (${:.4})", tokens, cost),
                                                                }
                                                            }
                                                        }
                                                        if *show_usage.read() {
                                                            Icon { width: 10, height: 10, icon: fi_icons::FiChevronDown, class: "ml-1" }
                                                        } else {
                                                            Icon { width: 10, height: 10, icon: fi_icons::FiChevronLeft, class: "ml-1" }
                                                        }
                                                    }
                                                    if *show_usage.read() {
                                                        div {
                                                            class: "mt-2 p-3 bg-app rounded-lg text-xs text-fg-muted font-mono",
                                                            div { class: "flex justify-between gap-4",
                                                                span { "Prompt:" }
                                                                span { "{usage.prompt_tokens}" }
                                                            }
                                                            if let Some(cached) = usage.cached_content_tokens {
                                                                if cached > 0 {
                                                                    div { class: "flex justify-between gap-4 text-emerald-400",
                                                                        span { "⚡ Cached:" }
                                                                        span { "-{cached}" }
                                                                    }
                                                                }
                                                            }
                                                            div { class: "flex justify-between gap-4",
                                                                span { "Completion:" }
                                                                span { "{usage.completion_tokens}" }
                                                            }
                                                            if let Some(thoughts) = usage.thoughts_tokens {
                                                                div { class: "flex justify-between gap-4",
                                                                    span { "Thoughts:" }
                                                                    span { "{thoughts}" }
                                                                }
                                                            }
                                                            div { class: "flex justify-between gap-4 mt-1 pt-1 border-t border-faint",
                                                                span { "Cost:" }
                                                                span { {format!("${:.6}", usage.cost.unwrap_or(0.0))} }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            } else {
                                rsx! {}
                            }
                        }
                    }
                    MessageCaption {
                        label: message.author.clone(),
                        created_at: message.created_at,
                        show_time,
                        align_right: is_user,
                    }
                }
            }
            }
        }
        MessageContent::Error { message: error_msg } => {
            let container_classes = "flex justify-start";
            let bubble_classes = "bg-red-900 border border-red-700 text-fg self-start mr-auto";

            rsx! {
                div {
                    class: "{container_classes}",
                    div {
                        class: "relative group",
                        div {
                            id: "message-bubble-{message.id}",
                            class: "rounded-lg p-4 max-w-3xl shadow-md {bubble_classes}",

                            div {
                                class: "flex items-start gap-3",
                                div {
                                    class: "flex-shrink-0 mt-1",
                                    Icon {
                                        width: 20,
                                        height: 20,
                                        icon: fi_icons::FiAlertCircle,
                                        class: "text-red-400"
                                    }
                                }
                                div {
                                    class: "flex-grow",
                                    div {
                                        class: "font-semibold text-sm mb-2",
                                        "Error"
                                    }
                                    div {
                                        class: "text-sm whitespace-pre-wrap",
                                        "{error_msg}"
                                    }
                                }
                            }
                        }
                        MessageCaption {
                            label: message.author.clone(),
                            created_at: message.created_at,
                            show_time,
                        }
                    }
                }
            }
        }
        _ => rsx! {},
    }
}

#[component]
pub fn LinkWithControls(href: String, text: String) -> Element {
    let DraftContext(draft) = use_context::<DraftContext>();
    let mut copied = use_signal(|| false);
    let mut is_hovered = use_signal(|| false);
    let mut pop_left = use_signal(|| false);
    let href_clone_for_copy = href.clone();
    let href_clone_for_summarize = href.clone();
    let unique_id = Uuid::new_v4().to_string();
    let unique_id_clone = unique_id.clone();

    rsx! {
        span {
            id: "link-control-{unique_id}",
            class: "relative inline-block",
            onmouseenter: move |_| {
                is_hovered.set(true);
                let unique_id_js = unique_id_clone.clone();
                spawn(async move {
                    let mut eval = document::eval(&format!(r#"
                        const el = document.getElementById('link-control-{}');
                        if (el) {{
                            const rect = el.getBoundingClientRect();
                            const windowWidth = window.innerWidth;
                            // If the element is within 150px of the right edge, pop left
                            return rect.right > (windowWidth - 150);
                        }}
                        return false;
                    "#, unique_id_js));

                    if let Ok(should_pop_left) = eval.recv::<bool>().await {
                        pop_left.set(should_pop_left);
                    }
                });
            },
            onmouseleave: move |_| is_hovered.set(false),
            a {
                href: "{href}",
                target: "_blank",
                rel: "noopener noreferrer",
                class: "text-primary-400 hover:text-primary-300",
                "{text}"
            }
            span {
                class: format!("inline-flex items-center absolute {} z-10 {} transition-opacity duration-200 bg-card rounded-lg p-1 shadow-lg border border-faint space-x-2",
                    if *pop_left.read() { "right-full mr-1" } else { "left-full ml-1" },
                    if *is_hovered.read() { "opacity-100" } else { "opacity-0" }
                ),

                button {
                    class: "p-1.5 text-fg-muted hover:text-fg rounded transition-colors",
                    onclick: move |evt| {
                        evt.stop_propagation();
                        let href_clone = href_clone_for_copy.clone();
                        spawn(async move {
                            if copy_to_clipboard(&href_clone).is_ok() {
                                copied.set(true);
                                sleep(Duration::from_secs(2)).await;
                                copied.set(false);
                            }
                        });
                    },
                    if *copied.read() {
                        Icon { width: 14, height: 14, icon: fi_icons::FiCheck }
                    } else {
                        Icon { width: 14, height: 14, icon: fi_icons::FiCopy }
                    }
                }
                button {
                    class: "p-1.5 text-fg-muted hover:text-fg rounded transition-colors",
                    onclick: move |evt| {
                        evt.stop_propagation();
                        let summary_prompt = format!("Please fetch {} and summarize.", href_clone_for_summarize);
                        crate::components::shared::set_chat_draft(draft, summary_prompt, None, true);
                    },
                    Icon { width: 14, height: 14, icon: fi_icons::FiFileText }
                }
            }
        }
    }
}

fn extract_bold_blocks(content: &str) -> Option<String> {
    let parts: Vec<&str> = content.split("**").collect();
    if parts.len() < 3 {
        return None;
    }
    let mut bolded = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 && !part.is_empty() {
            bolded.push(*part);
        }
    }
    if bolded.is_empty() {
        return None;
    }
    let summary = bolded.into_iter().take(3).collect::<Vec<_>>().join("... ");
    Some(summary)
}

#[component]
pub fn WelcomeMessage() -> Element {
    // Click-to-pounce, same feel as the app-menu mascot. The idle blink loop
    // lives inside `AnimatedTiger` and ends when this empty state unmounts.
    let mut pouncing = use_signal(|| false);
    rsx! {
        div {
            class: "flex flex-col items-center justify-center h-full text-fg-muted",
            // The mascot beside a pixel speech bubble, tops aligned, both on
            // the same 6px/5px pixel scale as the mockup (option B).
            div {
                class: "flex items-start gap-1.5 mb-6",
                div {
                    class: "cursor-pointer",
                    onclick: move |_| {
                        pouncing.set(true);
                        spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(320)).await;
                            pouncing.set(false);
                        });
                    },
                    crate::components::pixel_icons::AnimatedTiger {
                        pouncing,
                        width: 96,
                        height: 96,
                    }
                }
                crate::components::pixel_icons::PixelChatBubble { width: 80, height: 75 }
            }
            p {
                class: "text-lg",
                "Start a new conversation"
            }
        }
    }
}

#[cfg(test)]
mod bubble_sync_tests {
    use super::should_mirror_session_text;

    /// A reachable profile whose connect failed is left alone for a while,
    /// then tried again; a success clears the back-off.
    #[test]
    fn a_failing_reach_connect_is_not_retried_every_round() {
        use super::{reach_connect_due, record_reach_connect, REACH_CONNECT_RETRY};
        let t0 = std::time::Instant::now();
        let id = "reach-backoff-test";
        assert!(reach_connect_due(id, t0));
        record_reach_connect(id, false, t0);
        assert!(!reach_connect_due(id, t0 + std::time::Duration::from_secs(10)));
        assert!(reach_connect_due(id, t0 + REACH_CONNECT_RETRY));
        record_reach_connect(id, true, t0);
        assert!(reach_connect_due(id, t0));
    }

    #[test]
    fn finished_turn_still_reconciles_from_session_state() {
        // Regression (P-016): a bubble that mounted after its activity block
        // mirrors session_state. When the last chunks and the end of the turn
        // land in one poll, the mirror's first look is with generating=false;
        // skipping then froze the bubble short of the persisted reply.
        assert!(should_mirror_session_text(false, false));
    }

    #[test]
    fn non_owner_mirrors_while_generating() {
        assert!(should_mirror_session_text(false, true));
    }

    #[test]
    fn channel_owner_never_mirrors_until_its_channel_is_drained() {
        // Mirroring while the owner still has buffered chunks would double
        // the tail when the channel loop appends them afterwards.
        assert!(!should_mirror_session_text(true, true));
        assert!(!should_mirror_session_text(true, false));
    }
}
