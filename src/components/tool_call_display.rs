#![allow(non_snake_case)]
use super::chat::CodeBlock;
use super::markdown_renderer::ThinkingMarkdownRenderer;
use super::shared::{ToolCall, ToolCallStatus, UsageData};
use crate::settings::UiState;
use dioxus::prelude::*;
use dioxus_free_icons::{icons::fi_icons, Icon};

/// A chevron-headed disclosure. Extracted from `ToolCallDisplay`'s
/// Arguments/Response sections so the activity stream's inline row expansion
/// shows arguments with exactly the same affordance instead of a lookalike.
#[derive(Props, Clone, PartialEq)]
pub struct CollapsibleProps {
    pub label: String,
    /// Initial state only — the disclosure owns its open/closed signal after
    /// the first render, matching the old per-card behaviour.
    #[props(default)]
    pub open_default: bool,
    pub children: Element,
}

#[component]
pub fn Collapsible(props: CollapsibleProps) -> Element {
    let mut open = use_signal(|| props.open_default);
    rsx! {
        div {
            class: "flex flex-col",
            button {
                class: "flex items-center gap-1 text-sm font-semibold text-fg-muted hover:text-fg",
                onclick: move |_| open.toggle(),
                if *open.read() {
                    Icon { width: 16, height: 16, icon: fi_icons::FiChevronDown }
                } else {
                    Icon { width: 16, height: 16, icon: fi_icons::FiChevronRight }
                }
                "{props.label}"
            }
            if *open.read() {
                {props.children}
            }
        }
    }
}

/// The "connect your account" panel shown when a tool comes back
/// `AuthRequired`. Shared so the activity stream can surface the same call to
/// action without re-deriving the yellow idiom.
#[component]
pub fn AuthRequiredPanel(url: String) -> Element {
    rsx! {
        div {
            class: "flex flex-col gap-3 p-3 bg-app rounded mt-2 border border-yellow-700/50",
            div {
                class: "flex items-center gap-2 text-yellow-500",
                Icon { width: 18, height: 18, icon: fi_icons::FiLock }
                span { class: "font-medium", "Authentication Required" }
            }
            p { class: "text-sm text-fg-muted", "Please connect your account to proceed with this tool." }
            a {
                class: "px-4 py-2 bg-yellow-600 text-fg rounded hover:bg-yellow-500 text-center text-sm font-medium transition-colors w-fit flex items-center gap-2",
                href: "{url}",
                target: "_blank",
                "Connect Account"
                Icon { width: 14, height: 14, icon: fi_icons::FiExternalLink }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct ToolCallDisplayProps {
    pub tool_call: ToolCall,
    #[props(default)]
    pub usage: Option<UsageData>,
    #[props(default)]
    pub token_display_mode: String,
}

#[component]
pub fn ToolCallDisplay(props: ToolCallDisplayProps) -> Element {
    // Consume global UI state for default preferences (read-only for initial values)
    let ui_state = consume_context::<Signal<UiState>>();

    // Local signals initialized from global defaults - these are NOT synced back
    let show_arguments = use_signal(|| ui_state.read().default_tool_arguments_open);
    // Auto-expand response section for auth-required tools so user sees the connect button
    let show_response = use_signal(|| {
        if props.tool_call.status == ToolCallStatus::AuthRequired {
            true
        } else {
            ui_state.read().default_tool_response_open
        }
    });
    let mut show_thought = use_signal(|| ui_state.read().default_tool_thought_open);

    let status = props.tool_call.status;
    let response = props.tool_call.response.clone();
    // Use thought_summary (actual thinking content) not thought_signature (encrypted)
    let thought_content = props.tool_call.thought_summary.clone().unwrap_or_default();

    rsx! {
        div {
            class: "flex flex-col p-4 border rounded-lg shadow-sm bg-section overflow-hidden", // overflow-hidden prevents stretching
            div {
                class: "flex items-center gap-2 text-lg font-semibold text-fg",
                Icon {
                    width: 20,
                    height: 20,
                    icon: fi_icons::FiCpu
                }
                span { "{props.tool_call.server_name}" }
                span {
                    class: format!("text-sm font-mono px-2 py-1 rounded {}", match status {
                        ToolCallStatus::Running => "bg-blue-200 text-blue-800",
                        ToolCallStatus::Completed => "bg-green-200 text-green-800",
                        ToolCallStatus::Error => "bg-red-200 text-red-800",
                        ToolCallStatus::AuthRequired => "bg-yellow-200 text-yellow-800",
                    }),
                    "{status}"
                }
                if let Some(usage) = &props.usage {
                    if props.token_display_mode != "none" {
                       div {
                            class: "ml-auto text-xs text-fg-muted font-mono flex items-center gap-2",
                            if let Some(cost) = usage.cost {
                                span { class: "text-green-400", {format!("${:.6}", cost)} }
                            }
                            span { "{usage.total_tokens}t" }
                        }
                    }
                }
            }
            div {
                class: "mt-4 pt-4 border-t border-faint space-y-2", // Adjusted border color
                div {
                    class: "flex items-center gap-2",
                    span { class: "font-semibold text-fg-muted", "Tool:" }
                    span { class: "font-mono text-sm text-fg-muted", "{props.tool_call.tool_name}" }
                }

                // Thinking Process collapsible section (if present)
                if !thought_content.is_empty() {
                    div {
                        class: "flex flex-col",
                        button {
                            class: "flex items-center gap-1 text-sm font-semibold text-fg-muted hover:text-fg",
                            onclick: move |_| show_thought.toggle(),
                            if *show_thought.read() {
                                Icon {
                                    width: 16,
                                    height: 16,
                                    icon: fi_icons::FiChevronDown
                                }
                            } else {
                                Icon {
                                    width: 16,
                                    height: 16,
                                    icon: fi_icons::FiChevronRight
                                }
                            }
                            "Thinking Process"
                        }
                        if *show_thought.read() {
                            div {
                                class: "text-sm p-2 bg-app rounded mt-1",
                                ThinkingMarkdownRenderer {
                                    content: thought_content.clone(),
                                    compact: false,
                                }
                            }
                        }
                    }
                }

                // Arguments collapsible section
                Collapsible {
                    label: "Arguments".to_string(),
                    open_default: *show_arguments.read(),
                    div {
                        class: "overflow-x-auto max-w-full", // Prevent horizontal overflow
                        CodeBlock {
                            code: props.tool_call.arguments.clone(),
                            lang: "json".to_string()
                        }
                    }
                }

                // Response collapsible section
                Collapsible {
                    label: "Response".to_string(),
                    open_default: *show_response.read(),
                    if status == ToolCallStatus::AuthRequired {
                        AuthRequiredPanel { url: response.clone() }
                    } else if !response.is_empty() {
                        div {
                            class: "overflow-x-auto max-w-full",
                            CodeBlock {
                                code: response.clone(),
                                lang: "json".to_string()
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Session ids whose approved tool calls are ready to run. The approval-resume
/// effect in `ChatWindow` (chat.rs) drains it and runs every `Running` call
/// in those sessions with `user_approved = true`.
///
/// A global (not a `ChatWindow` context signal) so approvals given outside
/// the chat — the Agent time panel and the decision queue, which are mounted
/// beside `ChatWindow`, not under it — reach the same resume path. Every
/// approval, wherever it is clicked, goes through [`approve_held_call`].
pub static APPROVED_SESSIONS: GlobalSignal<std::collections::HashSet<String>> =
    Signal::global(std::collections::HashSet::new);

/// How a held call (a `PermissionRequest` message) is resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum HeldResolution {
    /// Turn it back into a `Running` ToolCall for the resume path to execute.
    Approve,
    /// Record it as an error result with this text; it never runs.
    Deny(String),
}

/// The response written into a call the user denied.
pub const DENIED_BY_USER: &str = "Denied by user.";

/// **Pure.** Resolve the held call `execution_id` in `session_id`. Returns the
/// resolved message, or `None` when the session or a still-held call with
/// that id isn't there (already answered, or never held).
pub fn resolve_held_call(
    state: &mut crate::session::SessionState,
    session_id: &str,
    execution_id: &str,
    resolution: &HeldResolution,
) -> Option<crate::components::chat::Message> {
    let session = state.sessions.get_mut(session_id)?;
    let msg = message_mut_by_execution_id(session, execution_id)?;
    let super::shared::MessageContent::PermissionRequest(tc) = &msg.content else {
        return None;
    };
    let mut resolved = tc.clone();
    match resolution {
        HeldResolution::Approve => resolved.status = ToolCallStatus::Running,
        HeldResolution::Deny(text) => {
            resolved.status = ToolCallStatus::Error;
            resolved.response = text.clone();
        }
    }
    msg.content = super::shared::MessageContent::ToolCall(resolved);
    Some(msg.clone())
}

/// **The approve path** every Approve button uses (the chat's permission and
/// skill prompts, the Agent time panel, the decision queue): flip the held
/// call to `Running` and hand its session to the approval-resume effect in
/// chat.rs, which runs it through `agent_time_gate(.., user_approved = true)`
/// and `dispatch_builtin_tool` / `use_mcp_tool` exactly as for any approval.
/// Returns whether a held call was found.
pub fn approve_held_call(
    mut session_state: Signal<crate::session::SessionState>,
    session_id: &str,
    execution_id: &str,
) -> bool {
    // An archived system session is read-only: nothing in it resumes.
    if crate::system_sessions::is_archive(session_id) {
        return false;
    }
    let found = resolve_held_call(
        &mut session_state.write(),
        session_id,
        execution_id,
        &HeldResolution::Approve,
    )
    .is_some();
    if found {
        APPROVED_SESSIONS.write().insert(session_id.to_string());
    } else {
        tracing::warn!(
            "approve: no held call {execution_id} in session {session_id}; nothing to run"
        );
    }
    found
}

/// **The deny path** every Deny button uses: record the held call as an
/// error result (`text`, normally [`DENIED_BY_USER`]) without running it.
/// Like a chat Deny, it does not resume the model. Returns whether a held
/// call was found.
pub fn deny_held_call(
    mut session_state: Signal<crate::session::SessionState>,
    session_id: &str,
    execution_id: &str,
    text: &str,
) -> bool {
    if crate::system_sessions::is_archive(session_id) {
        return false;
    }
    let found = resolve_held_call(
        &mut session_state.write(),
        session_id,
        execution_id,
        &HeldResolution::Deny(text.to_string()),
    )
    .is_some();
    if found {
        crate::session::SessionState::save_signal(&session_state, None);
    } else {
        tracing::warn!("deny: no held call {execution_id} in session {session_id}");
    }
    found
}

/// **Pure.** The still-held call in message `message_id` of `session_id`,
/// with the session's project id (for the decision log): `None` when the
/// session isn't hydrated or the message isn't a `PermissionRequest` any
/// more (already answered).
pub fn held_call_for_message(
    state: &crate::session::SessionState,
    session_id: &str,
    message_id: uuid::Uuid,
) -> Option<(ToolCall, Option<String>)> {
    let session = state.sessions.get(session_id)?;
    session.messages.iter().find(|m| m.id == message_id).and_then(|m| match &m.content {
        super::shared::MessageContent::PermissionRequest(tc) => Some((tc.clone(), session.project_id.clone())),
        _ => None,
    })
}

/// Resolve the held call in message `message_id` the way the bubble's
/// buttons do (`crate::request_permission_decision` lands here): the same
/// trust-decision log entry (`Approved` / `Denied`, none for a skill load,
/// like `SkillToolPermissionPrompt`), then [`approve_held_call`] or
/// [`deny_held_call`] with [`DENIED_BY_USER`]. Never authors a trust rule.
/// Returns whether a held call was found.
pub fn decide_held_message(
    session_state: Signal<crate::session::SessionState>,
    session_id: &str,
    message_id: uuid::Uuid,
    approve: bool,
) -> bool {
    let held = held_call_for_message(&session_state.peek(), session_id, message_id);
    let Some((tc, project_id)) = held else {
        tracing::warn!("permission decision: no held call in message {message_id} of session {session_id}");
        return false;
    };
    if !is_skill_invoke_request(&tc) {
        let args: serde_json::Value = serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
        crate::context::trust_store::log_decision(crate::context::trust_store::TrustDecision::new(
            if approve {
                crate::context::trust_store::DecisionKind::Approved
            } else {
                crate::context::trust_store::DecisionKind::Denied
            },
            tc.hold_rule_key.as_deref().unwrap_or(&tc.server_name),
            &tc.tool_name,
            crate::context::trust_store::arg_summary(&args),
            Some(session_id.to_string()),
            project_id,
            None,
        ));
    }
    if approve {
        approve_held_call(session_state, session_id, &tc.execution_id)
    } else {
        deny_held_call(session_state, session_id, &tc.execution_id, DENIED_BY_USER)
    }
}

/// After the person allowed profile pairs (in this chat or always) on the
/// held call of round `round_id`, approve the other calls of that round
/// still held only for pairs now allowed: those
/// `profile_flow::released_by_allowance` returns (the person's own turn,
/// never a risk hold, an unattended hold or a leftover from an earlier
/// round), in a chat that isn't running agent time, and whose run the
/// normal permission flow would allow without asking ([`normal_flow_allows`])
/// — so no gate but the flow guard held them. Each goes through the shared
/// approve path and is logged as Approved. Returns how many were released.
pub fn release_allowed_flow_holds(
    session_state: Signal<crate::session::SessionState>,
    settings: &crate::settings::Settings,
    planner: &crate::todo::PlannerState,
    session_id: &str,
    round_id: Option<&str>,
) -> usize {
    let Some(round_id) = round_id else { return 0 };
    // Agent time holds outside effects for the person, call by call.
    if planner.is_agent_time_session(session_id) || crate::agent_time_runtime::is_agent_time_chat_now(planner, session_id) {
        return 0;
    }
    let (calls, project_id) = {
        let state = session_state.peek();
        let Some(s) = state.sessions.get(session_id) else { return 0 };
        let policy = crate::mcp::manager::profile_flow::FlowPolicy::new(settings, &s.allowed_flows);
        let calls: Vec<ToolCall> = crate::mcp::manager::profile_flow::released_by_allowance(&s.messages, &policy, round_id)
            .into_iter()
            .filter(|tc| normal_flow_allows(settings, tc, s.project_id.as_deref()))
            .collect();
        (calls, s.project_id.clone())
    };
    for tc in &calls {
        let args: serde_json::Value = serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
        crate::context::trust_store::log_decision(crate::context::trust_store::TrustDecision::new(
            crate::context::trust_store::DecisionKind::Approved,
            tc.hold_rule_key.as_deref().unwrap_or(&tc.server_name),
            &tc.tool_name,
            crate::context::trust_store::arg_summary(&args),
            Some(session_id.to_string()),
            project_id.clone(),
            None,
        ));
        approve_held_call(session_state, session_id, &tc.execution_id);
    }
    calls.len()
}

/// **Pure.** The other calls waiting in `messages` that a trust rule just
/// authored covers, so one "always allow" answers every prompt it applies
/// to. Only plain permission holds from a turn the person started: never a
/// risk hold, a flow hold, an always-asks built-in, a tab read, a skill load
/// or a call from an unattended turn (those ask whatever the rules say).
pub fn covered_by_new_rule(
    messages: &[super::chat::Message],
    rule: &crate::context::permissions::TrustRule,
    project_id: Option<&str>,
) -> Vec<ToolCall> {
    messages
        .iter()
        .filter_map(|m| match &m.content {
            super::shared::MessageContent::PermissionRequest(tc)
                if tc.risk_reason.is_none()
                    && tc.hold_rule_key.is_none()
                    && tc.origin.is_some_and(|o| o.is_person())
                    && !crate::components::builtin_tools::always_asks(&tc.tool_name)
                    && !crate::hobbes_tabs::is_tab_tool(&tc.tool_name)
                    && !is_skill_invoke_request(tc) =>
            {
                let mut args: serde_json::Value =
                    serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
                crate::mcp::manager::profile_reach::strip_profile_arg(&tc.tool_name, &mut args);
                crate::context::trust::evaluate(
                    std::slice::from_ref(rule),
                    &tc.server_name,
                    &tc.tool_name,
                    &args,
                    &crate::context::trust::TrustCtx { project_id },
                )
                .map(|_| tc.clone())
            }
            _ => None,
        })
        .collect()
}

/// Approve every other call waiting in the session that `rule` covers
/// ([`covered_by_new_rule`]), logging each as a rule hit. Not during agent
/// time, which holds outside effects call by call.
pub fn release_rule_covered_holds(
    session_state: Signal<crate::session::SessionState>,
    planner: &crate::todo::PlannerState,
    session_id: &str,
    rule: &crate::context::permissions::TrustRule,
    skip_execution_id: &str,
) -> usize {
    if planner.is_agent_time_session(session_id) || crate::agent_time_runtime::is_agent_time_chat_now(planner, session_id) {
        return 0;
    }
    let (calls, project_id) = {
        let state = session_state.peek();
        let Some(s) = state.sessions.get(session_id) else { return 0 };
        let calls: Vec<ToolCall> = covered_by_new_rule(&s.messages, rule, s.project_id.as_deref())
            .into_iter()
            .filter(|tc| tc.execution_id != skip_execution_id)
            .collect();
        (calls, s.project_id.clone())
    };
    for tc in &calls {
        let args: serde_json::Value = serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
        crate::context::trust_store::log_decision(crate::context::trust_store::TrustDecision::new(
            crate::context::trust_store::DecisionKind::RuleHit,
            &tc.server_name,
            &tc.tool_name,
            crate::context::trust_store::arg_summary(&args),
            Some(session_id.to_string()),
            project_id.clone(),
            Some(rule.id.clone()),
        ));
        approve_held_call(session_state, session_id, &tc.execution_id);
    }
    calls.len()
}

/// **Pure.** Whether the normal permission flow would run `tc` without
/// asking: a trust rule matches it (as `McpManager::use_mcp_tool` matches
/// them, on the raw server name and the arguments without the profile
/// argument), or the global and per-server MCP permission allows it. A
/// server's per-tool always-allow list isn't visible here, so a call only it
/// would allow stays held for its own click (the safe side).
pub fn normal_flow_allows(settings: &crate::settings::Settings, tc: &ToolCall, project_id: Option<&str>) -> bool {
    let mut args: serde_json::Value = serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
    crate::mcp::manager::profile_reach::strip_profile_arg(&tc.tool_name, &mut args);
    let trusted = crate::context::trust::evaluate(
        &settings.permission_settings.trust_rules,
        &tc.server_name,
        &tc.tool_name,
        &args,
        &crate::context::trust::TrustCtx { project_id },
    )
    .is_some();
    let check_name = if crate::mcp::manager::is_composio_native(&tc.server_name) {
        crate::mcp::manager::COMPOSIO_NATIVE_PREFIX
    } else {
        tc.server_name.as_str()
    };
    trusted
        || settings.permission_settings.mcp_permission(check_name) == crate::context::permissions::PermissionStatus::Allowed
}

/// The message carrying this execution id, within one session.
fn message_mut_by_execution_id<'a>(
    session: &'a mut crate::session::Session,
    execution_id: &str,
) -> Option<&'a mut crate::components::chat::Message> {
    session.messages.iter_mut().find(|m| match &m.content {
        super::shared::MessageContent::ToolCall(tc) => tc.execution_id == execution_id,
        super::shared::MessageContent::PermissionRequest(tc) => tc.execution_id == execution_id,
        _ => false,
    })
}

#[derive(Props, Clone, PartialEq)]
pub struct PermissionPromptProps {
    pub tool_call: ToolCall,
    /// The session id of the tab this prompt is rendered in. MessageList only
    /// ever renders a PermissionPrompt for the active session's own messages
    /// (via SessionIdContext), so a click on this prompt can only ever be a
    /// click on the tab it's displayed in — that visible tab is the owner.
    /// Captured from context at click time, so the result still routes
    /// correctly even if the user switches tabs before clicking.
    pub session_id: String,
}

#[component]
pub fn PermissionPrompt(props: PermissionPromptProps) -> Element {
    let session_state = consume_context::<Signal<crate::session::SessionState>>();
    let mut settings = consume_context::<Signal<crate::settings::Settings>>();
    let settings_manager = consume_context::<Signal<crate::settings::SettingsManager>>();
    let planner = consume_context::<Signal<crate::todo::PlannerState>>();
    let tool_call = props.tool_call.clone();
    let tool_call_deny = tool_call.clone();
    // Captured from the visible tab's context at click time (see doc comment
    // on PermissionPromptProps::session_id) — this IS the owning session.
    let owning_session_id_deny = props.session_id.clone();
    let owning_session_id_approve = props.session_id.clone();

    // Trust-rule authoring context: what a rule created from THIS prompt
    // would cover. Terminal execs get a command-prefix rule (first two
    // tokens); everything else a server+tool rule; both optionally scoped
    // to the active session's project.
    let parsed_args: Option<serde_json::Value> =
        serde_json::from_str(&tool_call.arguments).ok();
    let command_prefix: Option<String> = parsed_args
        .as_ref()
        .filter(|_| {
            tool_call.server_name == crate::mcp::manager::HOBBES_TERMINAL_SERVER
                || tool_call.server_name == "local-on-demand"
        })
        .and_then(|a| a.get("command").and_then(|c| c.as_str()))
        .map(|cmd| {
            cmd.split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|p| !p.is_empty());
    // The owning tab's project, so "only in {project}" scopes a trust rule
    // to the project of the chat it was raised in (flow holds author no
    // rules: their choices allow profile pairs).
    let session_project: Option<(String, String)> = {
        let state = session_state.read();
        state
            .sessions
            .get(&props.session_id)
            .and_then(|s| s.project_id.clone())
            .and_then(|pid| {
                crate::services::project_tagger::project_title(&planner.read().projects, &pid)
                    .map(|t| (pid.clone(), t.to_string()))
            })
    };
    // A flow hold (profile_flow): content moving between profiles. Never
    // a trust rule: its choices allow its profile pairs, in this chat or
    // always. A key in the retired format (or an unattended act outside
    // home, which has no pairs) is approved or denied once.
    let flow_held = tool_call
        .hold_rule_key
        .as_deref()
        .is_some_and(|k| k.starts_with(crate::mcp::manager::profile_flow::FLOW_KEY_PREFIX));
    let held_flow = tool_call
        .hold_rule_key
        .as_deref()
        .and_then(crate::mcp::manager::profile_flow::parse_held_flow)
        .filter(|h| !h.sources.is_empty());
    let rule_server = tool_call.server_name.clone();
    let allow_label = match &command_prefix {
        Some(p) => format!("Always allow `{p}`"),
        None => format!(
            "Always allow {} on {}",
            tool_call.tool_name, tool_call.server_name
        ),
    };
    // The Hobbes tab reading another conversation (hobbes_tabs): "always"
    // turns the setting on instead of writing a trust rule, so the setting
    // stays the one place that permission lives.
    let tab_read = crate::hobbes_tabs::is_tab_tool(&tool_call.tool_name);
    let allow_label = if tab_read { crate::hobbes_tabs::ALWAYS_LABEL.to_string() } else { allow_label };
    let session_project = if tab_read { None } else { session_project };
    // The tab being read, by name: from memory when it is open, else its
    // row, looked up off the UI thread (P-017).
    let mut tab_target = use_signal(|| None::<String>);
    use_hook({
        // The tab pinned at mint ("current" → the tab the person was in),
        // else the id the model gave.
        let target = tab_read
            .then(|| {
                tool_call.target_session_id.clone().or_else(|| {
                    parsed_args.as_ref().and_then(|a| a.get("session_id")).and_then(|v| v.as_str()).map(str::to_string)
                })
            })
            .flatten();
        move || {
            if let Some(id) = target {
                spawn(async move {
                    let label = crate::hobbes_tabs::tab_label(session_state, &id).await;
                    tab_target.set(Some(label));
                });
            }
        }
    });
    let tab_description: Option<String> = tab_read.then(|| {
        if tool_call.tool_name == crate::hobbes_tabs::TAB_LIST {
            "Hobbes wants to list your other conversations (titles, projects and last activity).".to_string()
        } else {
            match tab_target.read().as_deref() {
                Some(label) => format!("Hobbes wants to read your conversation {label}."),
                None => "Hobbes wants to read another of your conversations.".to_string(),
            }
        }
    });
    let mut make_rule = use_signal(|| false);
    let mut scope_to_project = use_signal(|| false);

    // Built-ins that always ask can't be pre-approved: no trust-rule option.
    let always_asks = crate::components::builtin_tools::always_asks(&tool_call.tool_name);
    // Held by the call risk gate (a destructive call from a voice or
    // unattended turn): asked every time, so no trust-rule option either —
    // a rule would bypass nothing here, yet loosen typed chat.
    let risk_reason = tool_call.risk_reason.clone();
    let risk_held = risk_reason.is_some();
    // Held because the turn wasn't started by the person (a Heartbeat wake):
    // outside effects there ask every time whatever the trust rules say, so
    // the rule option would promise something it can't do.
    let unattended_held = !tab_read
        && crate::components::builtin_tools::effective_origin(&tool_call, &props.session_id).is_unattended()
        && crate::heartbeat::trust::gate_verdict(
            true,
            &tool_call.tool_name,
            parsed_args.as_ref().unwrap_or(&serde_json::Value::Null),
            false,
        ) == crate::heartbeat::trust::HeartbeatVerdict::ForceApproval;
    // HOBBES_PROJECT_MERGE states what moves. Titles and to-dos are in
    // memory; the chat count is an index lookup run off the UI thread
    // (P-017), filled in when it lands.
    let mut merge_chats = use_signal(|| None::<usize>);
    let merge_args: Option<(String, Vec<String>)> = (tool_call.tool_name == "HOBBES_PROJECT_MERGE")
        .then(|| {
            parsed_args.as_ref().and_then(|a| {
                crate::todo::handlers::validate_project_merge(&planner.read(), a).ok()
            })
        })
        .flatten();
    use_hook({
        let ids = merge_args.as_ref().map(|(_, m)| m.clone());
        move || {
            if let Some(ids) = ids {
                spawn(async move {
                    let n = crate::services::project_tagger::count_sessions_tagged(session_state, ids).await;
                    merge_chats.set(Some(n));
                });
            }
        }
    });
    let merge_description: Option<String> = if tool_call.tool_name == "HOBBES_PROJECT_MERGE" {
        Some(match &merge_args {
            Some((keep, merge)) => crate::todo::handlers::project_merge_preview(
                &planner.read(),
                keep,
                merge,
                *merge_chats.read(),
            ),
            None => {
                let why = parsed_args
                    .as_ref()
                    .map(|a| crate::todo::handlers::validate_project_merge(&planner.read(), a))
                    .and_then(|r| r.err())
                    .unwrap_or_else(|| "its arguments couldn't be read".to_string());
                format!("This merge can't run as asked: {why}. Approving it changes nothing.")
            }
        })
    } else {
        None
    };

    // Shared decision logger with this prompt's identity.
    let decision_base = {
        let tc = tool_call.clone();
        let args = parsed_args.clone().unwrap_or(serde_json::Value::Null);
        let session_id = props.session_id.clone();
        let project_id = session_project.as_ref().map(|(id, _)| id.clone());
        move |kind: crate::context::trust_store::DecisionKind,
              rule_id: Option<String>| {
            crate::context::trust_store::log_decision(
                crate::context::trust_store::TrustDecision::new(
                    kind,
                    tc.hold_rule_key.as_deref().unwrap_or(&tc.server_name),
                    &tc.tool_name,
                    crate::context::trust_store::arg_summary(&args),
                    Some(session_id.clone()),
                    project_id.clone(),
                    rule_id,
                ),
            );
        }
    };
    let log_on_deny = decision_base.clone();
    let log_on_approve = decision_base.clone();
    // The flow choices (not on a risk hold, which asks every time).
    let flow_choices = held_flow.clone().filter(|_| !risk_held);
    let flow_always_label = flow_choices
        .as_ref()
        .map(|h| crate::mcp::manager::profile_flow::always_label(&settings.peek(), h))
        .unwrap_or_default();
    let allow_flows = {
        let held = flow_choices.clone();
        let session_id = props.session_id.clone();
        let execution_id = tool_call.execution_id.clone();
        let round_id = tool_call.round_id.clone();
        let log = decision_base;
        move |always: bool| {
            let Some(held) = held.clone() else { return };
            let pairs = held.pairs();
            if always {
                {
                    let mut s = settings.write();
                    for f in &pairs {
                        s.add_profile_flow(&f.from, &f.to);
                    }
                }
                let snapshot = settings.peek().clone();
                if let Err(e) = settings_manager.read().save(&snapshot) {
                    tracing::error!("settings save failed: {e}");
                }
                log(crate::context::trust_store::DecisionKind::ApprovedRuleCreated, None);
            } else {
                let mut state_sig = session_state;
                let flows = {
                    let mut state = state_sig.write();
                    state.sessions.get_mut(&session_id).map(|s| {
                        for f in pairs {
                            if !s.allowed_flows.contains(&f) {
                                s.allowed_flows.push(f);
                            }
                        }
                        s.allowed_flows.clone()
                    })
                };
                if let Some(flows) = flows {
                    crate::session_events::log_event(
                        &session_id,
                        crate::session_events::SessionEvent::FlowsAllowed { flows },
                    );
                    crate::session::SessionState::save_async(&session_state.read(), None);
                }
                log(crate::context::trust_store::DecisionKind::Approved, None);
            }
            approve_held_call(session_state, &session_id, &execution_id);
            // Other calls held only for pairs now allowed run too.
            release_allowed_flow_holds(
                session_state,
                &settings.peek(),
                &planner.peek(),
                &session_id,
                round_id.as_deref(),
            );
        }
    };
    let mut allow_in_chat = allow_flows.clone();
    let mut allow_always = allow_flows;

    rsx! {
        div {
            class: "flex flex-col p-4 border rounded-lg shadow-sm bg-yellow-900 border-yellow-700",
            div {
                class: "flex items-center gap-2 text-lg font-semibold text-yellow-100",
                Icon {
                    width: 20,
                    height: 20,
                    icon: fi_icons::FiShield
                }
                "Permission Required"
            }
            div {
                class: "mt-4 pt-4 border-t border-yellow-800 space-y-2 text-yellow-200",
                if let Some(reason) = tool_call.hold_reason.clone() {
                    p { class: "font-medium text-yellow-100", "{reason}" }
                }
                if let Some(reason) = risk_reason.clone() {
                    p { class: "font-medium text-yellow-100", "Held because this {reason}." }
                }
                p {
                    "The AI wants to use the tool "
                    span { class: "font-mono text-sm", "{tool_call.tool_name}" }
                    " from the server "
                    span { class: "font-mono text-sm", "{tool_call.server_name}" }
                    "."
                }
                // What is actually being approved. For the terminal that's
                // the command itself — approving a shell command you can't
                // read is not an approval.
                {
                    let detail: Option<(&'static str, String)> = serde_json::from_str::<serde_json::Value>(&tool_call.arguments)
                        .ok()
                        .and_then(|args| {
                            if let Some(cmd) = args.get("command").and_then(|c| c.as_str()) {
                                let mut line = cmd.to_string();
                                if let Some(cwd) = args.get("cwd").and_then(|c| c.as_str()) {
                                    line = format!("cd {cwd} && {line}");
                                }
                                Some(("Command", line))
                            } else if args.as_object().is_some_and(|o| !o.is_empty()) {
                                serde_json::to_string_pretty(&args)
                                    .ok()
                                    .map(|p| ("Arguments", p))
                            } else {
                                None
                            }
                        });
                    rsx! {
                        if let Some((label, mut text)) = detail {
                            {
                                if text.chars().count() > 1200 {
                                    text = format!("{}…", text.chars().take(1200).collect::<String>());
                                }
                                rsx! {
                                    div {
                                        p { class: "text-xs uppercase tracking-wider text-yellow-400 mb-1", "{label}" }
                                        pre {
                                            class: "rounded bg-black/40 p-3 text-sm font-mono text-yellow-100 whitespace-pre-wrap break-all max-h-48 overflow-y-auto",
                                            "{text}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(desc) = merge_description {
                    p { class: "font-semibold text-yellow-100", "{desc}" }
                }
                if let Some(desc) = tab_description {
                    p { class: "font-semibold text-yellow-100", "{desc}" }
                }
                p { "Do you want to allow this?" }
                if always_asks || risk_held {
                    p { class: "text-xs text-yellow-200/70", "Hobbes asks every time for this one; it can't be set to always allow." }
                } else if unattended_held {
                    p { class: "text-xs text-yellow-200/70", "Hobbes started this turn on its own, so it asks before anything that acts outside Hobbes. Reads run without asking." }
                }
                // Trust-rule authoring at the moment of decision (the skill
                // prompt's remember-choice idiom). Never for a flow hold:
                // its choices are the buttons below.
                if !always_asks && !risk_held && !flow_held && !unattended_held {
                div {
                    class: "flex flex-col gap-1 pt-1",
                    div {
                        class: "flex items-center gap-2 text-yellow-200/80",
                        input {
                            r#type: "checkbox",
                            id: "trust-rule-make",
                            class: "w-4 h-4 accent-white/50 cursor-pointer",
                            checked: *make_rule.read(),
                            onchange: move |_| {
                                let v = !*make_rule.peek();
                                make_rule.set(v);
                            }
                        }
                        label {
                            r#for: "trust-rule-make",
                            class: "text-xs cursor-pointer select-none font-mono",
                            "{allow_label}"
                        }
                    }
                    if let Some((_, title)) = &session_project {
                        div {
                            class: "flex items-center gap-2 ml-6 text-yellow-200/60",
                            input {
                                r#type: "checkbox",
                                id: "trust-rule-project",
                                class: "w-3.5 h-3.5 accent-white/50 cursor-pointer",
                                disabled: !*make_rule.read(),
                                checked: *scope_to_project.read(),
                                onchange: move |_| {
                                    let v = !*scope_to_project.peek();
                                    scope_to_project.set(v);
                                }
                            }
                            label {
                                r#for: "trust-rule-project",
                                class: "text-xs cursor-pointer select-none",
                                "only in {title}"
                            }
                        }
                    }
                }
                }
            }
            div {
                class: if flow_choices.is_some() { "mt-4 flex flex-wrap justify-end gap-2" } else { "mt-4 flex justify-end gap-4" },
                button {
                    class: "px-4 py-2 rounded-md bg-input text-fg hover:bg-gray-500",
                    onclick: move |_| {
                        log_on_deny(crate::context::trust_store::DecisionKind::Denied, None);
                        // Deny: the shared deny path (also used by the
                        // Agent time panel and the decision queue).
                        deny_held_call(
                            session_state,
                            &owning_session_id_deny,
                            &tool_call_deny.execution_id,
                            DENIED_BY_USER,
                        );
                    },
                    "Deny"
                }
                button {
                    class: "px-4 py-2 rounded-md bg-green-600 text-fg hover:bg-green-500",
                    onclick: move |_| {
                        let owning_session_id = owning_session_id_approve.clone();
                        // "Always" on a tab read turns the setting on (saved
                        // like any settings edit) rather than writing a rule.
                        if *make_rule.peek() && tab_read && !risk_held {
                            crate::hobbes_tabs::allow_always(&mut settings.write());
                            let snapshot = settings.peek().clone();
                            if let Err(e) = settings_manager.read().save(&snapshot) {
                                tracing::error!("settings save failed: {e}");
                            }
                            log_on_approve(
                                crate::context::trust_store::DecisionKind::ApprovedRuleCreated,
                                None,
                            );
                        } else if *make_rule.peek() && !risk_held && !unattended_held {
                            // Author the rule first (when asked), then approve.
                            let rule = crate::context::permissions::TrustRule {
                                id: uuid::Uuid::new_v4().to_string(),
                                server: rule_server.clone(),
                                tool: Some(tool_call.tool_name.clone()),
                                command_prefix: command_prefix.clone(),
                                project_id: (*scope_to_project.peek())
                                    .then(|| session_project.as_ref().map(|(id, _)| id.clone()))
                                    .flatten(),
                                created_at: chrono::Utc::now(),
                            };
                            let covering = rule.clone();
                            let rule_id = settings.write().add_trust_rule(rule);
                            let snapshot = settings.peek().clone();
                            if let Err(e) = settings_manager.read().save(&snapshot) {
                                tracing::error!("trust rule save failed: {e}");
                            }
                            log_on_approve(
                                crate::context::trust_store::DecisionKind::ApprovedRuleCreated,
                                Some(rule_id.clone()),
                            );
                            // The other prompts this rule answers run too.
                            release_rule_covered_holds(
                                session_state,
                                &planner.peek(),
                                &owning_session_id,
                                &crate::context::permissions::TrustRule { id: rule_id, ..covering },
                                &tool_call.execution_id,
                            );
                        } else {
                            log_on_approve(
                                crate::context::trust_store::DecisionKind::Approved,
                                None,
                            );
                        }
                        // Approve: the shared approve path — flips the call
                        // to Running and signals the resume effect in chat.rs.
                        // The owning session is the tab this prompt is
                        // rendered in (captured from context at click time,
                        // see PermissionPromptProps::session_id) — the
                        // executor may run after the user has switched tabs,
                        // so this must not be re-derived from the active tab.
                        approve_held_call(session_state, &owning_session_id, &tool_call.execution_id);
                    },
                    if flow_choices.is_some() { "Allow once" } else { "Approve" }
                }
                if flow_choices.is_some() {
                    button {
                        class: "px-4 py-2 rounded-md bg-input text-fg hover:bg-gray-500",
                        onclick: move |_| allow_in_chat(false),
                        "Allow in this chat"
                    }
                    button {
                        class: "px-4 py-2 rounded-md bg-input text-fg hover:bg-gray-500",
                        onclick: move |_| allow_always(true),
                        "{flow_always_label}"
                    }
                }
            }
        }
    }
}

/// Whether a held permission request is the model asking to load a skill —
/// those render as the skill approval bubble (`SkillPermissionPrompt`, the same
/// one `/slash` raises) instead of the generic tool prompt.
pub fn is_skill_invoke_request(tool_call: &ToolCall) -> bool {
    tool_call.tool_name == "HOBBES_INVOKE_SKILL"
}

/// The `SkillCall` the skill bubble displays for a held `HOBBES_INVOKE_SKILL`.
/// Only the name, arguments and execution id are shown by the prompt.
fn skill_call_from_invoke(tool_call: &ToolCall) -> super::shared::SkillCall {
    let args: serde_json::Value =
        serde_json::from_str(&tool_call.arguments).unwrap_or(serde_json::Value::Null);
    let field = |key: &str| {
        args.get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    super::shared::SkillCall {
        execution_id: tool_call.execution_id.clone(),
        skill_name: field("name"),
        arguments: field("arguments"),
        status: super::shared::SkillCallStatus::Pending,
        origin: tool_call.origin,
        ..Default::default()
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct SkillToolPermissionPromptProps {
    pub tool_call: ToolCall,
    /// Owning session — same contract as `PermissionPromptProps::session_id`.
    pub session_id: String,
    pub profile_color: String,
}

/// Approval bubble for a model-initiated skill load. Wraps the shared
/// `SkillPermissionPrompt` (Approve / Deny + "Always allow this skill") and
/// resolves the held tool call the way `PermissionPrompt` does: Approve turns it
/// back into a `Running` ToolCall and signals the resume path in chat.rs, which
/// loads the skill and continues the turn; Deny records an error result.
#[component]
pub fn SkillToolPermissionPrompt(props: SkillToolPermissionPromptProps) -> Element {
    let session_state = consume_context::<Signal<crate::session::SessionState>>();
    let skill_call = skill_call_from_invoke(&props.tool_call);

    rsx! {
        div {
            class: format!("relative group rounded-2xl {} shadow-md overflow-hidden", props.profile_color),
            div {
                class: "px-4 pt-3 pb-1 text-[10px] font-bold opacity-60 uppercase tracking-[0.2em]",
                "> SKILL COMMAND"
            }
            crate::components::skill_call_display::SkillPermissionPrompt {
                skill_call: skill_call,
                on_approve: {
                    let session_id = props.session_id.clone();
                    move |execution_id: String| {
                        approve_held_call(session_state, &session_id, &execution_id);
                    }
                },
                on_deny: {
                    let session_id = props.session_id.clone();
                    move |execution_id: String| {
                        deny_held_call(session_state, &session_id, &execution_id, DENIED_BY_USER);
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::message_mut_by_execution_id;
    use super::{is_skill_invoke_request, skill_call_from_invoke};

    #[test]
    fn skill_invoke_request_maps_to_skill_bubble() {
        let tc = crate::components::shared::ToolCall {
            execution_id: "e1".into(),
            server_name: "hobbes-core".into(),
            tool_name: "HOBBES_INVOKE_SKILL".into(),
            arguments: r#"{"name":"news","arguments":"tech"}"#.into(),
            ..Default::default()
        };
        assert!(is_skill_invoke_request(&tc));
        let sc = skill_call_from_invoke(&tc);
        assert_eq!(sc.execution_id, "e1");
        assert_eq!(sc.skill_name, "news");
        assert_eq!(sc.arguments, "tech");

        let other = crate::components::shared::ToolCall {
            tool_name: "HOBBES_SET_TIMER".into(),
            ..Default::default()
        };
        assert!(!is_skill_invoke_request(&other));
    }
    use crate::components::chat::Message;
    use crate::components::shared::{MessageContent, ToolCall, ToolCallStatus};
    use crate::session::{Session, SessionState};

    fn new_session() -> (SessionState, String) {
        let mut state = SessionState::default();
        let id = state.create_session_raw(None);
        (state, id)
    }

    fn tool_call_message(execution_id: &str) -> Message {
        Message {
            id: uuid::Uuid::new_v4(),
            author: "Hobbes".to_string(),
            content: MessageContent::ToolCall(ToolCall {
                execution_id: execution_id.to_string(),
                server_name: "test-server".to_string(),
                tool_name: "test-tool".to_string(),
                status: ToolCallStatus::Completed,
                ..Default::default()
            }),
            attachments: vec![],
            comments: vec![],
            created_at: chrono::Utc::now(),
            usage: None,
        }
    }

    fn permission_request_message(execution_id: &str) -> Message {
        Message {
            id: uuid::Uuid::new_v4(),
            author: "Hobbes".to_string(),
            content: MessageContent::PermissionRequest(ToolCall {
                execution_id: execution_id.to_string(),
                server_name: "test-server".to_string(),
                tool_name: "test-tool".to_string(),
                status: ToolCallStatus::Running,
                ..Default::default()
            }),
            attachments: vec![],
            comments: vec![],
            created_at: chrono::Utc::now(),
            usage: None,
        }
    }

    fn text_message(text: &str) -> Message {
        Message {
            id: uuid::Uuid::new_v4(),
            author: "User".to_string(),
            content: MessageContent::Text {
                content: text.to_string(),
                thought_signature: None,
                thought_summary: None,
                signature_provider: None,
            },
            attachments: vec![],
            comments: vec![],
            created_at: chrono::Utc::now(),
            usage: None,
        }
    }

    fn session_with_messages(messages: Vec<Message>) -> (SessionState, String) {
        let (mut state, id) = new_session();
        {
            let session: &mut Session = state.sessions.get_mut(&id).unwrap();
            session.messages = messages;
        }
        (state, id)
    }

    #[test]
    fn finds_tool_call_by_execution_id() {
        let (mut state, id) = session_with_messages(vec![
            text_message("hello"),
            tool_call_message("exec-1"),
        ]);
        let session = state.sessions.get_mut(&id).unwrap();
        let found = message_mut_by_execution_id(session, "exec-1");
        assert!(found.is_some());
        match &found.unwrap().content {
            MessageContent::ToolCall(tc) => assert_eq!(tc.execution_id, "exec-1"),
            other => panic!("expected ToolCall, got {other:?}"),
        }
    }

    #[test]
    fn finds_permission_request_by_execution_id() {
        let (mut state, id) = session_with_messages(vec![
            text_message("hello"),
            permission_request_message("exec-2"),
        ]);
        let session = state.sessions.get_mut(&id).unwrap();
        let found = message_mut_by_execution_id(session, "exec-2");
        assert!(found.is_some());
        match &found.unwrap().content {
            MessageContent::PermissionRequest(tc) => assert_eq!(tc.execution_id, "exec-2"),
            other => panic!("expected PermissionRequest, got {other:?}"),
        }
    }

    #[test]
    fn held_call_for_message_finds_only_a_still_held_request() {
        let held = permission_request_message("exec-h");
        let done = tool_call_message("exec-d");
        let (mut state, id) = session_with_messages(vec![held.clone(), done.clone()]);
        state.sessions.get_mut(&id).unwrap().project_id = Some("proj-1".into());
        let (tc, project) = super::held_call_for_message(&state, &id, held.id).unwrap();
        assert_eq!(tc.execution_id, "exec-h");
        assert_eq!(project.as_deref(), Some("proj-1"));
        assert!(super::held_call_for_message(&state, &id, done.id).is_none());
        assert!(super::held_call_for_message(&state, "no-such-session", held.id).is_none());
        // Resolved (as the buttons do): no longer held.
        super::resolve_held_call(&mut state, &id, "exec-h", &super::HeldResolution::Approve).unwrap();
        assert!(super::held_call_for_message(&state, &id, held.id).is_none());
    }

    /// Stored sessions may hold calls the retired guard held, with keys in
    /// its format: they still load, offer no pair choices, and approve or
    /// deny once. A session's allowed pairs round-trip.
    #[test]
    fn old_format_flow_holds_still_resolve_once() {
        for (i, key) in ["profile-flow:pg>local", "profile-flow:act>pg", "profile-flow:ac+pg>cm"].iter().enumerate() {
            for approve in [true, false] {
                let mut msg = permission_request_message(&format!("exec-old-{i}"));
                if let MessageContent::PermissionRequest(tc) = &mut msg.content {
                    tc.hold_reason = Some("This writes to Puget in a conversation that has read Clearmirror data.".into());
                    tc.hold_rule_key = Some(key.to_string());
                }
                // Through serde, as a stored row would arrive.
                let msg: Message = serde_json::from_value(serde_json::to_value(&msg).unwrap()).unwrap();
                let (mut state, id) = session_with_messages(vec![msg.clone()]);
                let (tc, _) = super::held_call_for_message(&state, &id, msg.id).unwrap();
                assert!(crate::mcp::manager::profile_flow::parse_held_flow(tc.hold_rule_key.as_deref().unwrap()).is_none());
                // Confirmable aloud too, once.
                let spoken = crate::call_risk::pending_risk_hold(&state.sessions[&id].messages).unwrap();
                assert!(spoken.reason.starts_with("writes to Puget"), "{}", spoken.reason);
                let how = if approve {
                    super::HeldResolution::Approve
                } else {
                    super::HeldResolution::Deny(super::DENIED_BY_USER.to_string())
                };
                super::resolve_held_call(&mut state, &id, &tc.execution_id, &how).unwrap();
                assert!(super::held_call_for_message(&state, &id, msg.id).is_none());
                assert!(state.sessions[&id].allowed_flows.is_empty(), "never allows a flow");
            }
        }
        let (mut state, id) = new_session();
        let s = state.sessions.get_mut(&id).unwrap();
        s.allowed_flows.push(crate::context::permissions::ProfileFlow { from: "pg".into(), to: "cm".into() });
        let back: Session = serde_json::from_value(serde_json::to_value(&*s).unwrap()).unwrap();
        assert_eq!(back.allowed_flows, s.allowed_flows);
        // An old row without the field loads empty.
        let mut old = serde_json::to_value(&*s).unwrap();
        old.as_object_mut().unwrap().remove("allowed_flows");
        assert!(serde_json::from_value::<Session>(old).unwrap().allowed_flows.is_empty());
    }

    #[test]
    fn returns_none_for_text_message() {
        let (mut state, id) = session_with_messages(vec![text_message("just text")]);
        let session = state.sessions.get_mut(&id).unwrap();
        assert!(message_mut_by_execution_id(session, "exec-3").is_none());
    }

    #[test]
    fn returns_none_for_unknown_execution_id() {
        let (mut state, id) = session_with_messages(vec![
            tool_call_message("exec-known"),
            permission_request_message("exec-known-2"),
        ]);
        let session = state.sessions.get_mut(&id).unwrap();
        assert!(message_mut_by_execution_id(session, "exec-unknown").is_none());
    }

    /// Releasing a flow hold never skips the normal permission flow: only a
    /// call that flow would run without asking may go with its siblings.
    #[test]
    fn released_holds_must_pass_the_normal_permission_flow() {
        use crate::context::permissions::{ToolCategory, TrustRule};
        let tc = ToolCall {
            server_name: "composio-native:Clearmirror.ai".into(),
            tool_name: "GMAIL_SEND_EMAIL".into(),
            arguments: r#"{"to":"a@b.c","hobbes_profile":"Clearmirror.ai"}"#.into(),
            ..Default::default()
        };
        // Auto-approval off: the call would ask, so it stays held.
        let mut s = crate::settings::Settings::default();
        s.permission_settings.auto_approval_enabled = false;
        assert!(!super::normal_flow_allows(&s, &tc, None));
        // Auto-approval on for MCP: the normal flow runs it.
        s.permission_settings.auto_approval_enabled = true;
        s.permission_settings.granular_permissions.insert(ToolCategory::Mcp, true);
        assert!(super::normal_flow_allows(&s, &tc, None));
        // …unless Composio is set to ask.
        s.permission_settings.mcp_server_permissions.insert(crate::mcp::manager::COMPOSIO_NATIVE_PREFIX.into(), false);
        assert!(!super::normal_flow_allows(&s, &tc, None));
        // A trust rule for exactly this tool lets it through.
        s.permission_settings.trust_rules.push(TrustRule {
            id: "r".into(),
            server: tc.server_name.clone(),
            tool: Some(tc.tool_name.clone()),
            command_prefix: None,
            project_id: None,
            created_at: chrono::Utc::now(),
        });
        assert!(super::normal_flow_allows(&s, &tc, None));
    }
}
