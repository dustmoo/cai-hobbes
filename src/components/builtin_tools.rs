// Dioxus Signal types are held across .await — not real locks, just Dioxus marker types.
#![allow(clippy::await_holding_invalid_type)]

//! Single dispatch point for Hobbes' built-in ("virtual server") tools.
//!
//! These tools are intercepted *before* MCP dispatch because they operate on app
//! state — `SessionState`, the skill registry, the permission manager — that
//! `McpManager` does not own. `McpClientType::NativeCore` therefore has no
//! executor: reaching it means interception was missed, and it returns an
//! explicit "this is a Hobbes bug" error.
//!
//! Two call sites dispatch built-ins:
//!
//! 1. `stream_manager.rs` — the normal streaming path.
//! 2. `chat.rs` — the permission-approval resume path, which re-runs tool calls
//!    left in `Running` after the user approves them.
//!
//! Both must agree on the complete tool list. When they drifted, `HOBBES_SET_TIMER`
//! and `HOBBES_INVOKE_SKILL` worked on the streaming path but hit the NativeCore
//! bug error whenever the same turn happened to resume from an approval. Routing
//! both sites through [`dispatch_builtin_tool`] is what keeps them in sync — add
//! new built-ins here, never at a call site.

use crate::components::shared::{ToolCall, ToolCallStatus};
use crate::context::permissions::{PermissionManager, PermissionStatus, SkillInvoker};
use crate::mcp::manager::McpContext;
use crate::session::SessionState;
use crate::settings::Settings;
use crate::skills::SkillRegistry;
use dioxus::prelude::*;

/// Every tool name handled by [`dispatch_builtin_tool`].
///
/// Mirrors the match arms below, and must stay in sync with the schemas
/// advertised by `CoreClient::list_tools` (`src/mcp/core_client.rs`) — a tool
/// declared there but missing here is advertised to the model and then fails as
/// an unintercepted NativeCore call.
///
/// Deliberately *not* consulted by `dispatch_builtin_tool` as an early-out: a
/// guard would mean a new match arm whose name was omitted here silently fell
/// through to MCP, trading a loud failure for a quiet one. This exists to
/// document the contract and to let the test below catch drift.
#[allow(dead_code)]
pub const BUILTIN_TOOLS: &[&str] = &[
    "HOBBES_PAGE_RESULT",
    "HOBBES_UPDATE_SCRATCHPAD",
    "HOBBES_WRITE_HANDOFF",
    "HOBBES_INVOKE_SKILL",
    "HOBBES_UNLOAD_SKILL",
    "HOBBES_SET_TIMER",
    "HOBBES_LIST_TIMERS",
    "HOBBES_CANCEL_TIMER",
    "HOBBES_FLEET_STATUS",
    "HOBBES_MESSAGE_PARENT",
    "HOBBES_MESSAGE_WORKER",
    "HOBBES_TODO_CREATE",
    "HOBBES_TODO_UPDATE",
    "HOBBES_TODO_LIST",
    "HOBBES_PLAN_DAY",
    "HOBBES_TIME_BLOCK",
    "HOBBES_PROJECT_UPSERT",
    "HOBBES_PROJECT_LIST",
    "HOBBES_PROJECT_MERGE",
    "HOBBES_CALENDAR_LIST",
    "HOBBES_DISPATCH",
    "HOBBES_DECISIONS",
    "HOBBES_TIME_GOALS",
    "HOBBES_AGENT_TIME",
    "HOBBES_TAB_LIST",
    "HOBBES_TAB_READ",
    "HOBBES_TAB_SEND",
];

#[allow(dead_code)]
pub fn is_builtin_tool(name: &str) -> bool {
    BUILTIN_TOOLS.contains(&name)
}

/// Whether a tool belongs to the `hobbes-planner` virtual server. Used both to
/// gate dispatch on `settings.planner_enabled` and to withhold the tool
/// definitions from the prompt when the planner is off (system_context.rs).
/// Rewrite any non-null `linked_session` values in todo create/update args
/// from name-or-id references to resolved fleet session ids. Returns
/// `Ok(None)` when nothing needed resolving (avoids a clone on the hot
/// path), `Err` with a live-session listing on failure.
fn resolve_linked_sessions(
    args: &serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    let has_refs = ["todos", "updates"].iter().any(|key| {
        args.get(key).and_then(|v| v.as_array()).is_some_and(|items| {
            items.iter().any(|i| {
                i.get("linked_session").is_some_and(|v| v.is_string())
            })
        })
    });
    if !has_refs {
        return Ok(None);
    }
    let live = crate::fleet::shared().snapshot();
    let mut out = args.clone();
    for key in ["todos", "updates"] {
        if let Some(items) = out.get_mut(key).and_then(|v| v.as_array_mut()) {
            for item in items {
                let Some(reference) = item.get("linked_session").and_then(|v| v.as_str())
                else {
                    continue;
                };
                let id = crate::fleet::resolve_session_ref(&live, reference)?;
                item["linked_session"] = serde_json::Value::String(id);
            }
        }
    }
    Ok(Some(out))
}

/// Whether a tool belongs to the fleet family — gated on
/// `fleet_enabled && fleet_available()` both at dispatch and when withholding
/// definitions from the prompt (system_context.rs).
pub fn is_fleet_tool(name: &str) -> bool {
    name == "HOBBES_FLEET_STATUS"
}

pub fn is_planner_tool(name: &str) -> bool {
    name.starts_with("HOBBES_TODO_")
        || matches!(
            name,
            "HOBBES_PLAN_DAY" | "HOBBES_TIME_BLOCK" | "HOBBES_PROJECT_UPSERT"
                | "HOBBES_PROJECT_LIST" | "HOBBES_PROJECT_MERGE" | "HOBBES_CALENDAR_LIST" | "HOBBES_DISPATCH" | "HOBBES_DECISIONS"
                | "HOBBES_TIME_GOALS" | "HOBBES_AGENT_TIME"
        )
}

/// The tools behind the `experimental_agent_time` release gate
/// ([`Settings::agent_time_enabled`]): withheld from every prompt
/// (system_context.rs) and refused at dispatch while it is off.
pub fn is_experimental_agent_tool(name: &str) -> bool {
    matches!(name, "HOBBES_AGENT_TIME" | "HOBBES_DECISIONS")
}

/// The refusal a gated tool gets while Agent time / Decisions are hidden.
pub const EXPERIMENTAL_AGENT_TOOL_REFUSAL: &str =
    "Agent time and the decision queue aren't available in this version of Hobbes. \
     If you need the user's decision, ask them directly in this chat.";

/// The agent-time tool family. Never offered to an ordinary chat: it is not
/// in `PlannerClient::list_tools`, and the agent-time runtime adds
/// `PlannerClient::agent_time_tools()` only to a session for which
/// [`agent_time_tool_visible`] holds. Dispatch refuses it from any other
/// session regardless (belt and braces).
pub fn is_agent_time_tool(name: &str) -> bool {
    name == "HOBBES_AGENT_TIME"
}

/// Whether `session_id` is the leased agent-time session — the condition
/// for offering (and dispatching) `HOBBES_AGENT_TIME`. For the prompt-side
/// tool list (`PromptBuilder::with_agent_time_tools`, set by chat.rs).
pub fn agent_time_tool_visible(planner: &crate::todo::PlannerState, session_id: &str) -> bool {
    planner.is_agent_time_session(session_id)
}

/// What the agent-time gate tells a tool-call site to do.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentTimeGate {
    /// Continue through the normal flow (built-in dispatch / MCP permission).
    Proceed,
    /// Hold the call as a `PermissionRequest` without consulting trust rules
    /// or always-allow (streaming path only).
    ForceApproval,
    /// Refuse: write this as the call's error result.
    Refuse(String),
}

/// **The agent-time scope gate** (SYMBIOTIC_PLANNER.md §3), run by BOTH
/// tool-call sites — the streaming path (`stream_manager.rs`) and the
/// approval-resume path (`chat.rs`) — before built-in dispatch and before
/// `McpManager::use_mcp_tool`'s permission check, for every tool call.
/// A no-op (`Proceed`) for chats that are not agent-time chats. Records
/// every gated call on the run's log and persists it (the decision itself
/// is the pure `agent_time_runtime::gate_decision`).
pub fn agent_time_gate(
    deps: BuiltinToolCtx,
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
    user_approved: bool,
) -> AgentTimeGate {
    use crate::agent_time_runtime as rt;
    // Budget is checked at every call too, not only on usage events and the
    // tick: an over-budget run is stopped here, and the call below is then
    // refused as an ended run.
    if deps.planner.peek().is_agent_time_session(session_id) {
        rt::enforce_now(deps.planner, deps.session_state);
    }
    let decision = {
        let planner = deps.planner.peek();
        rt::gate_decision(&rt::GateInput {
            is_agent_time_chat: rt::is_agent_time_chat_now(&planner, session_id),
            leased: planner.is_agent_time_session(session_id),
            intent_declared: rt::intent_declared(&planner, session_id),
            tool: &tool_call.tool_name,
            args: args_json,
            user_approved,
        })
    };
    let summary = || crate::context::trust_store::arg_summary(args_json);
    match decision {
        rt::GateDecision::NotAgentTime => AgentTimeGate::Proceed,
        rt::GateDecision::Proceed { record } => {
            if let Some(verdict) = record {
                rt::record_call(deps.planner, session_id, &tool_call.tool_name, &summary(), verdict);
            }
            AgentTimeGate::Proceed
        }
        rt::GateDecision::ApprovedByUser => {
            rt::note(
                deps.planner,
                session_id,
                &tool_call.tool_name,
                &format!("{} [approved by the user]", summary()),
            );
            AgentTimeGate::Proceed
        }
        rt::GateDecision::ForceApproval => {
            rt::record_call(
                deps.planner,
                session_id,
                &tool_call.tool_name,
                &summary(),
                crate::todo::agent_time::ScopeVerdict::NeedsApproval,
            );
            AgentTimeGate::ForceApproval
        }
        rt::GateDecision::Refuse { message, record } => {
            if let Some(verdict) = record {
                rt::record_call(deps.planner, session_id, &tool_call.tool_name, &summary(), verdict);
            }
            tracing::info!(
                session_id,
                tool = %tool_call.tool_name,
                "Agent-time gate refused a tool call"
            );
            AgentTimeGate::Refuse(message)
        }
    }
}

/// The origin of the turn that minted `tool_call`: its stamp
/// (`ToolCall::origin`, written by `stream_manager` from the session's
/// harness-set `turn_origin`, never by the model). An unstamped call — a
/// legacy row — counts as unattended in a system session (the safe side:
/// the pre-merge Heartbeat session's calls were all unattended) and as the
/// person's elsewhere.
pub fn effective_origin(tool_call: &ToolCall, session_id: &str) -> crate::session::TurnOrigin {
    tool_call.origin.unwrap_or_else(|| {
        if crate::system_sessions::is_system(session_id) {
            crate::session::TurnOrigin::Heartbeat
        } else {
            crate::session::TurnOrigin::User
        }
    })
}

/// Stamp a freshly minted call with the origin of the turn minting it
/// (`stream_manager`, for every call the model emits). Overwrites whatever
/// the call carried: the origin is the harness's to say, never the model's.
pub fn stamp_turn_origin(tool_call: &mut ToolCall, origin: crate::session::TurnOrigin) {
    tool_call.origin = Some(origin);
    // Like the origin, a tab read's sources are the harness's to stamp
    // (`hobbes_tabs::stamp_read_sources`), never carried in from a mint.
    tool_call.read_sources.clear();
    // So is a risk hold's reason (`risk_hold_reason`), and a flow hold's
    // reason and pairs (`profile_flow::flow_hold`, stamped after this).
    tool_call.risk_reason = None;
    tool_call.hold_reason = None;
    tool_call.hold_rule_key = None;
    // And the tab a "current" alias was pinned to
    // (`hobbes_tabs::pin_current_target`, which runs right after this).
    tool_call.target_session_id = None;
}

/// **The Heartbeat scope gate**, run by BOTH tool-call sites right after
/// [`agent_time_gate`] (when that says `Proceed`) and before built-in
/// dispatch and `use_mcp_tool`'s permission check. Trust follows the turn,
/// not the session: a no-op for every call but one minted by an unattended
/// turn (a Heartbeat wake, [`effective_origin`]); there, the agent-time
/// scope rules apply (`heartbeat::trust`): Allow proceeds; an outside tool
/// that isn't a plain read proceeds to the normal permission flow (trust
/// rules, always-allow, or a prompt); Hobbes' own held built-ins are held as
/// a `PermissionRequest` every time (`ForceApproval`); Deny is refused. On the resume path the call's own stamp is read, so an approval
/// keeps the rules of the turn that raised it.
pub fn heartbeat_gate(
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
    user_approved: bool,
) -> AgentTimeGate {
    let unattended = effective_origin(tool_call, session_id).is_unattended();
    match crate::heartbeat::trust::gate_verdict(unattended, &tool_call.tool_name, args_json, user_approved) {
        crate::heartbeat::trust::HeartbeatVerdict::Proceed => AgentTimeGate::Proceed,
        crate::heartbeat::trust::HeartbeatVerdict::ForceApproval => AgentTimeGate::ForceApproval,
        crate::heartbeat::trust::HeartbeatVerdict::Refuse(message) => {
            tracing::info!(session_id, tool = %tool_call.tool_name, "Heartbeat gate refused a tool call");
            AgentTimeGate::Refuse(message)
        }
    }
}

/// **The tab-read gate** (`hobbes_tabs`): `HOBBES_TAB_LIST` / `_READ` run
/// only in the live Hobbes session (refused anywhere else), freely while
/// `Settings::hobbes_read_tabs` is on, and are held for the person's
/// approval (`ForceApproval`) while it is off — a Heartbeat wake's call
/// too, so an unattended turn never reads silently. Everything it reads is
/// harness state (the setting, the session id, `user_approved` from the
/// resume path), never the model's output. A no-op for every other tool.
pub fn tab_read_gate(deps: BuiltinToolCtx, tool_call: &ToolCall, session_id: &str, user_approved: bool) -> AgentTimeGate {
    let read_tabs = deps.settings.peek().hobbes_read_tabs;
    match crate::hobbes_tabs::tab_gate(
        &tool_call.tool_name,
        crate::hobbes_tabs::tab_tools_offered(session_id),
        read_tabs,
        user_approved,
    ) {
        crate::hobbes_tabs::TabGate::Proceed => AgentTimeGate::Proceed,
        crate::hobbes_tabs::TabGate::Ask => AgentTimeGate::ForceApproval,
        crate::hobbes_tabs::TabGate::Refuse(message) => {
            tracing::info!(session_id, tool = %tool_call.tool_name, "Tab-read gate refused a tool call");
            AgentTimeGate::Refuse(message)
        }
    }
}

/// **The tab-send gate** (`hobbes_tabs::send_gate`): `HOBBES_TAB_SEND`
/// runs only in the live Hobbes session, only with
/// `Settings::hobbes_send_to_tabs` on, and only in a turn the person started
/// (typed or spoken, from the call's own origin stamp: an unattended or
/// unstamped call is refused). Refuse or Proceed, never an approval hold:
/// the tool has no prompt of its own. Reads harness state only. A no-op for
/// every other tool.
pub fn tab_send_gate(deps: BuiltinToolCtx, tool_call: &ToolCall, session_id: &str) -> AgentTimeGate {
    if tool_call.tool_name != crate::hobbes_tabs::TAB_SEND {
        return AgentTimeGate::Proceed;
    }
    let enabled = deps.settings.peek().hobbes_send_to_tabs;
    match crate::hobbes_tabs::send_gate(crate::hobbes_tabs::tab_tools_offered(session_id), enabled, tool_call.origin) {
        Ok(()) => AgentTimeGate::Proceed,
        Err(message) => {
            tracing::info!(session_id, tool = %tool_call.tool_name, "Tab-send gate refused a tool call");
            AgentTimeGate::Refuse(message)
        }
    }
}

/// **The call risk gate** (`call_risk`): judges what a call would do —
/// rules only, no LLM — for calls minted by a voice-relayed turn
/// (`TurnOrigin::Voice`), an unattended one ([`effective_origin`]), or a
/// turn nobody is present for in an ordinary chat (a fired timer, a relay or
/// returned work: `chat_queue::turn_absent`, [`risk_gate_applies`]); a
/// no-op (`Proceed`) for a turn the person typed. Safe proceeds into the normal flow
/// (always-allow and trust rules included); Malformed is refused with a
/// message telling the model what to fix (the person isn't asked);
/// Destructive is held as a `PermissionRequest` whatever always-allow or
/// trust rules say (`ForceApproval`; the streaming path stamps the reason,
/// [`risk_hold_reason`]) and runs once the person approves
/// (`user_approved` on the resume path). Reads only the harness's origin
/// stamp and `user_approved`, never model output. Logs one INFO line per
/// non-Safe verdict: tool name, origin and verdict kind only.
pub fn risk_gate(
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
    user_approved: bool,
) -> AgentTimeGate {
    use crate::call_risk::{classify, decide, RiskGate};
    let origin = effective_origin(tool_call, session_id);
    if !risk_gate_applies(tool_call, session_id) {
        return AgentTimeGate::Proceed;
    }
    let risk = classify(&tool_call.server_name, &tool_call.tool_name, args_json);
    let decision = decide(&risk, user_approved);
    if risk != crate::call_risk::Risk::Safe {
        let action = match &decision {
            RiskGate::Proceed => "approved",
            RiskGate::Hold { .. } => "held",
            RiskGate::Refuse(_) => "refused",
        };
        tracing::info!(
            tool = %tool_call.tool_name,
            origin = ?origin,
            verdict = risk.kind(),
            action,
            "Call risk gate"
        );
    }
    match decision {
        RiskGate::Proceed => AgentTimeGate::Proceed,
        RiskGate::Hold { .. } => AgentTimeGate::ForceApproval,
        RiskGate::Refuse(message) => AgentTimeGate::Refuse(message),
    }
}

/// The reason to stamp on a call the streaming path is holding
/// (`ToolCall::risk_reason`): `Some` when the risk gate applies to its
/// origin and judges it Destructive, else `None`. Pure apart from the
/// origin lookup; logs nothing.
pub fn risk_hold_reason(tool_call: &ToolCall, args_json: &serde_json::Value, session_id: &str) -> Option<String> {
    if !risk_gate_applies(tool_call, session_id) {
        return None;
    }
    match crate::call_risk::classify(&tool_call.server_name, &tool_call.tool_name, args_json) {
        crate::call_risk::Risk::Destructive { reason } => Some(reason),
        _ => None,
    }
}

/// Whether the call risk gate judges `tool_call`: its turn's origin is a
/// voice or unattended one, or nobody is present for the turn running in
/// `session_id` (`chat_queue::turn_absent`: a timer, relay or returned work
/// in an ordinary chat — the person's origin, but nobody watching). Both are
/// harness state, never model output. The Heartbeat gate's reach is
/// unchanged: it reads the origin alone.
pub fn risk_gate_applies(tool_call: &ToolCall, session_id: &str) -> bool {
    crate::call_risk::gate_applies_to(
        effective_origin(tool_call, session_id),
        crate::components::chat_queue::turn_absent(session_id),
    )
}

/// The stricter of two gate results: Refuse > ForceApproval > Proceed; on a
/// tie the first is kept (so a Heartbeat refusal keeps its own message).
pub fn stricter_gate(first: AgentTimeGate, second: AgentTimeGate) -> AgentTimeGate {
    let rank = |g: &AgentTimeGate| match g {
        AgentTimeGate::Proceed => 0,
        AgentTimeGate::ForceApproval => 1,
        AgentTimeGate::Refuse(_) => 2,
    };
    if rank(&second) > rank(&first) {
        second
    } else {
        first
    }
}

/// All scope gates in order: the tab-send gate's refusal first (it reads
/// only harness state and has no hold, so its specific message wins), then
/// agent time, then (when it proceeds) the Heartbeat's, then the call risk
/// gate, then the tab-read gate. The one
/// entry point the two tool-call sites use, so neither can run one gate
/// without the others. The risk gate composes with whatever came before it
/// (the stricter result wins, so a Heartbeat hold of a malformed call is
/// refused, and a refusal stays a refusal); for a typed turn it is a no-op,
/// so typed chat is exactly as before.
pub fn scope_gates(
    deps: BuiltinToolCtx,
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
    user_approved: bool,
) -> AgentTimeGate {
    if let refused @ AgentTimeGate::Refuse(_) = tab_send_gate(deps, tool_call, session_id) {
        return refused;
    }
    let earlier = match agent_time_gate(deps, tool_call, args_json, session_id, user_approved) {
        AgentTimeGate::Proceed => heartbeat_gate(tool_call, args_json, session_id, user_approved),
        other => other,
    };
    if matches!(earlier, AgentTimeGate::Refuse(_)) {
        return earlier;
    }
    match stricter_gate(earlier, risk_gate(tool_call, args_json, session_id, user_approved)) {
        AgentTimeGate::Proceed => tab_read_gate(deps, tool_call, session_id, user_approved),
        other => other,
    }
}

/// The app-state signals a built-in handler may need.
#[derive(Clone, Copy)]
pub struct BuiltinToolCtx {
    pub session_state: Signal<SessionState>,
    pub settings: Signal<Settings>,
    pub skill_registry: Signal<SkillRegistry>,
    pub permission_manager: Signal<PermissionManager>,
    pub mcp_context: Signal<McpContext>,
    /// The global planner (to-dos, day plans, time blocks) — shared across all
    /// chat tabs, unlike the per-session state above.
    pub planner: Signal<crate::todo::PlannerState>,
    /// The UI command bus — dispatch uses it to focus a freshly created
    /// assignment tab (SwitchToSession opens unknown ids as new tabs).
    pub chat_command: Signal<Option<crate::components::chat_input::ChatCommand>>,
}

/// Hand a planner todo to a headless Claude Code run — the exact code path
/// `HOBBES_DISPATCH { target: "claude_code" }` takes, so the planner's
/// "Dispatch to a background agent" and the model's tool call cannot drift.
///
/// `parent_session_id` is the review chat (if any) that gets the result
/// handed back when the run finishes — `None` when there is no conversation
/// to resume (e.g. a bare planner-row dispatch with no chat opened for it).
pub(crate) fn dispatch_todo_to_background(
    deps: BuiltinToolCtx,
    todo_id: &str,
    model: Option<String>,
    parent_session_id: Option<String>,
) -> Result<String, String> {
    let mut args = serde_json::json!({ "todo_id": todo_id, "target": "claude_code" });
    if let Some(m) = model {
        args["model"] = serde_json::Value::String(m);
    }
    crate::todo::dispatch::handle_dispatch(
        deps,
        &args,
        &crate::todo::dispatch::RealClaudeSpawner,
        parent_session_id.as_deref(),
    )
}

pub struct BuiltinOutcome {
    pub status: ToolCallStatus,
    pub response: String,
    /// Whether the caller should persist `SessionState` after writing the result
    /// back into the message. Pagination is turn-local and skips the write; the
    /// scratchpad, skills, and timers must survive a restart.
    pub persist: bool,
}

/// Whether this tool call is a model `HOBBES_INVOKE_SKILL` that must wait for
/// the user's approval before it runs. The streaming path asks this first and,
/// when true, parks the call as a `PermissionRequest` (the same hold-and-resume
/// mechanism MCP tool calls use) instead of dispatching it; the approval-resume
/// path then dispatches with `user_approved = true`.
///
/// Unknown skills and `disable_model_invocation` skills return `false` — they
/// are hard errors inside [`invoke_skill`], not something approval can unlock.
/// A skill that is already loaded in this session was approved when it loaded,
/// so re-invoking it (e.g. to reload an idle-stubbed manual) needs no new prompt.
pub fn skill_invoke_needs_approval(
    deps: BuiltinToolCtx,
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
) -> bool {
    if tool_call.tool_name != "HOBBES_INVOKE_SKILL" {
        return false;
    }
    let name = args_json.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let Some(skill) = deps.skill_registry.read().get_skill(name) else {
        return false;
    };
    if skill.metadata.disable_model_invocation {
        return false;
    }
    let already_loaded = deps
        .session_state
        .read()
        .sessions
        .get(session_id)
        .is_some_and(|s| s.loaded_skills.contains_key(&skill.metadata.name));
    if already_loaded {
        return false;
    }
    // Only Ask raises the bubble. Off is refused by `invoke_skill` with an error.
    deps.permission_manager
        .read()
        .check_skill_permission(&skill.metadata.name, SkillInvoker::Model)
        == PermissionStatus::RequiresPrompt
}

/// Built-ins that ask the person every single time, whatever their trust
/// rules or always-allow lists say: irreversible changes to their own
/// records. Trust rules never apply to built-ins (they are evaluated only in
/// `McpManager::use_mcp_tool`), and there is no "always allow" for these —
/// the approval prompt hides the trust-rule option for them.
pub fn always_asks(tool_name: &str) -> bool {
    tool_name == "HOBBES_PROJECT_MERGE"
}

/// Whether the streaming path must hold this built-in call as a
/// `PermissionRequest` (the same hold-and-resume mechanism MCP calls use)
/// instead of dispatching it: an [`always_asks`] tool (unless its feature
/// is off, so dispatch refuses it straight away), or a model skill load
/// that needs approval ([`skill_invoke_needs_approval`]). The approval-resume
/// path in chat.rs dispatches with `user_approved = true`.
pub fn builtin_needs_approval(
    deps: BuiltinToolCtx,
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
) -> bool {
    if always_asks(&tool_call.tool_name) {
        return !is_planner_tool(&tool_call.tool_name) || deps.settings.peek().planner_enabled;
    }
    skill_invoke_needs_approval(deps, tool_call, args_json, session_id)
}

/// `HOBBES_PROJECT_MERGE`: fold `merge_ids` into `keep_id` through the same
/// path Manage projects uses (`merge_projects_persisted` + `finish_merge`,
/// whose disk half runs on a blocking thread). Refused unless the person
/// approved this very call (`user_approved` — only the approval-resume path
/// sets it; the streaming path always holds the call first).
async fn project_merge_tool(
    deps: BuiltinToolCtx,
    args_json: &serde_json::Value,
    user_approved: bool,
) -> (ToolCallStatus, String) {
    if !deps.settings.peek().planner_enabled {
        return (ToolCallStatus::Error, "The planner is disabled in Settings.".to_string());
    }
    if !user_approved {
        return (
            ToolCallStatus::Error,
            "HOBBES_PROJECT_MERGE needs the user's approval every time, and this call wasn't approved. Nothing was merged."
                .to_string(),
        );
    }
    let validated = crate::todo::handlers::validate_project_merge(&deps.planner.peek(), args_json);
    let (keep_id, merge_ids) = match validated {
        Ok(v) => v,
        Err(e) => return (ToolCallStatus::Error, e),
    };
    let (keep_title, merged_titles) = {
        let planner = deps.planner.peek();
        let title = |id: &str| {
            planner
                .projects
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.title.clone())
                .unwrap_or_else(|| id.to_string())
        };
        (title(&keep_id), merge_ids.iter().map(|id| title(id)).collect::<Vec<_>>())
    };
    let manager = crate::settings::SettingsManager::new(crate::get_settings_path());
    let merged = crate::components::planner_view::manage_projects::merge_projects_persisted(
        deps.planner,
        deps.session_state,
        deps.settings,
        &manager,
        &keep_id,
        &merge_ids,
    );
    match merged {
        Ok((outcome, job)) => {
            let chats =
                crate::components::planner_view::manage_projects::finish_merge(job, deps.session_state).await;
            (
                ToolCallStatus::Completed,
                format!(
                    "Merged {} into '{}' [{}]: {} to-do(s) and {} chat(s) moved; the merged names are now its aliases.",
                    merged_titles.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(", "),
                    keep_title,
                    keep_id,
                    outcome.moved_todos.len(),
                    chats
                ),
            )
        }
        Err(e) => (ToolCallStatus::Error, format!("Nothing was merged: {e}")),
    }
}

/// Run `tool_call` if it is a built-in, otherwise return `None` so the caller
/// falls through to normal MCP dispatch.
///
/// `user_approved` is true only on the approval-resume path: the user just
/// clicked Approve on this call's permission bubble, which satisfies the skill
/// gate for this one invocation.
///
/// Only computes the result — writing it back into the message, persisting, and
/// recording it in tool-call history stay with the caller, since the two sites
/// differ there.
pub async fn dispatch_builtin_tool(
    deps: BuiltinToolCtx,
    tool_call: &ToolCall,
    args_json: &serde_json::Value,
    session_id: &str,
    profile_id: Option<&String>,
    user_approved: bool,
) -> Option<BuiltinOutcome> {
    let mut session_state = deps.session_state;

    match tool_call.tool_name.as_str() {
        // Needs SessionState.page_queue, which McpManager doesn't have.
        "HOBBES_PAGE_RESULT" => {
            let page_budget = crate::session::compute_page_budget(
                &deps.settings.read(),
                session_state.read().sessions.get(session_id),
            );
            let (status, response) =
                session_state
                    .write()
                    .handle_page_result(args_json, "", page_budget);
            Some(BuiltinOutcome {
                status,
                response,
                persist: false,
            })
        }

        "HOBBES_UPDATE_SCRATCHPAD" => {
            let (status, response) = session_state.write().handle_scratchpad_update(
                args_json,
                session_id,
                &deps.settings.read(),
            );
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        "HOBBES_WRITE_HANDOFF" => {
            let (status, response) =
                crate::handoff::handle_write_handoff(&mut session_state.write(), args_json, session_id);
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        "HOBBES_SET_TIMER" => {
            // An intention must name a to-do whose worker is running, or it
            // could only ever fire at its deadline. Checked here because the
            // planner lives outside SessionState.
            let planner = deps.planner.read();
            if let Some(todo_id) = args_json
                .get("until_worker_done")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                if let Err(msg) = crate::timers::validate_worker_target(todo_id, planner.todo(todo_id)) {
                    return Some(BuiltinOutcome {
                        status: ToolCallStatus::Error,
                        response: msg,
                        persist: false,
                    });
                }
            }
            let (status, response) = session_state.write().handle_set_timer(args_json, session_id, |id| {
                planner.todo(id).map(|t| t.title.clone())
            });
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        "HOBBES_LIST_TIMERS" => {
            let planner = deps.planner.read();
            let (status, response) = session_state
                .read()
                .handle_list_timers(session_id, |id| planner.todo(id).map(|t| t.title.clone()));
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        "HOBBES_FLEET_STATUS" => {
            // Belt + braces with the prompt-side withholding: a stale prompt
            // can still emit the call after the fleet is switched off.
            if !(deps.settings.read().fleet_enabled && crate::fleet::fleet_available()) {
                return Some(BuiltinOutcome {
                    status: ToolCallStatus::Error,
                    response: "Fleet observation is disabled in Settings.".to_string(),
                    persist: false,
                });
            }
            let now = chrono::Utc::now();
            let today = chrono::Local::now().date_naive();
            let live = crate::fleet::shared().snapshot();
            let ended_today: Vec<crate::fleet::FleetSession> =
                crate::fleet::store::sessions_active_on(today)
                    .into_iter()
                    .filter(|r| !live.sessions.contains_key(&r.id))
                    .collect();
            let filter = args_json.get("session").and_then(|v| v.as_str());
            let links = crate::todo::handlers::linked_session_pairs(&deps.planner.read());
            let report = crate::fleet::briefs::status_report(
                &live,
                &ended_today,
                filter,
                &links,
                now,
                today,
            );
            Some(BuiltinOutcome {
                status: ToolCallStatus::Completed,
                response: serde_json::to_string_pretty(&report)
                    .unwrap_or_else(|_| report.to_string()),
                persist: false,
            })
        }

        "HOBBES_CANCEL_TIMER" => {
            let (status, response) = session_state
                .write()
                .handle_cancel_timer(args_json, session_id);
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        "HOBBES_INVOKE_SKILL" => {
            let (status, response) =
                invoke_skill(deps, args_json, session_id, profile_id, user_approved, tool_call.origin).await;
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        "HOBBES_UNLOAD_SKILL" => {
            let (status, response) = unload_skill(deps, args_json, session_id);
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        // Dispatch relay (todo::relay): parent ↔ its own chat workers only,
        // refused by mode and link inside the handlers.
        "HOBBES_MESSAGE_PARENT" => {
            let (status, response) =
                crate::todo::relay::handle_message_parent(deps, args_json, session_id);
            Some(BuiltinOutcome { status, response, persist: true })
        }

        "HOBBES_MESSAGE_WORKER" => {
            let (status, response) =
                crate::todo::relay::handle_message_worker(deps, args_json, session_id);
            Some(BuiltinOutcome { status, response, persist: true })
        }

        // The Hobbes tab reading other conversations (hobbes_tabs):
        // read-only; the gate is re-checked inside. Persisted: a read
        // carries the tab's company sources into this session.
        "HOBBES_TAB_LIST" | "HOBBES_TAB_READ" => {
            let (status, response) =
                crate::hobbes_tabs::dispatch(
                deps,
                &tool_call.tool_name,
                args_json,
                tool_call.target_session_id.as_deref(),
                session_id,
                &tool_call.execution_id,
                user_approved,
            )
            .await;
            Some(BuiltinOutcome { status, response, persist: true })
        }

        // The Hobbes tab passing a message into one of the person's tabs
        // and waiting for its reply (tab_send). The gate is re-checked
        // inside. Persisted: the outgoing relay, and a reply's sources.
        "HOBBES_TAB_SEND" => {
            let (status, response) = crate::tab_send::dispatch(deps, tool_call, args_json, session_id).await;
            Some(BuiltinOutcome { status, response, persist: true })
        }

        "HOBBES_PROJECT_MERGE" => {
            let (status, response) = project_merge_tool(deps, args_json, user_approved).await;
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        name if is_planner_tool(name) => {
            let (status, response) = run_planner_tool(deps, name, args_json, session_id);
            // Planner mutations persist through todo::store inside the handler;
            // this flag persists the *session* so the tool response written into
            // the message survives a restart.
            Some(BuiltinOutcome {
                status,
                response,
                persist: true,
            })
        }

        _ => None,
    }
}

/// Execute one of the `hobbes-planner` tools against the global planner state.
///
/// Planner days are user-local, so "today" is `Local::now()`, not UTC. The
/// handlers write through to `todo::store` themselves (`persist: true`).
fn run_planner_tool(
    deps: BuiltinToolCtx,
    tool_name: &str,
    args_json: &serde_json::Value,
    session_id: &str,
) -> (ToolCallStatus, String) {
    if !deps.settings.read().planner_enabled {
        return (
            ToolCallStatus::Error,
            "The planner is disabled in Settings.".to_string(),
        );
    }
    if is_experimental_agent_tool(tool_name) && !deps.settings.read().agent_time_enabled() {
        return (ToolCallStatus::Error, EXPERIMENTAL_AGENT_TOOL_REFUSAL.to_string());
    }

    use crate::todo::handlers;
    let mut planner = deps.planner;
    let today = chrono::Local::now().date_naive();

    // `linked_session` values may be session names; resolve them to fleet
    // session ids at this edge (the handlers stay fleet-free and receive
    // pre-resolved ids). Errors name what IS live.
    let resolved_args: serde_json::Value;
    let args_json: &serde_json::Value =
        if matches!(tool_name, "HOBBES_TODO_CREATE" | "HOBBES_TODO_UPDATE") {
            match resolve_linked_sessions(args_json) {
                Ok(Some(v)) => {
                    resolved_args = v;
                    &resolved_args
                }
                Ok(None) => args_json,
                Err(e) => return (ToolCallStatus::Error, e),
            }
        } else {
            args_json
        };

    match tool_name {
        "HOBBES_TODO_CREATE" => {
            handlers::handle_todo_create(&mut planner.write(), args_json, session_id, today, true)
        }
        "HOBBES_TODO_UPDATE" => {
            // session_id threads through so `status: in_progress` opens an
            // agent-actor focus session attributed to this chat (the same
            // provenance source as TodoOrigin::Ai in HOBBES_TODO_CREATE) and
            // auto-links the todo to this session when unlinked.
            handlers::handle_todo_update(&mut planner.write(), args_json, session_id, today, true)
        }
        "HOBBES_TODO_LIST" => handlers::handle_todo_list(&planner.read(), args_json, today),
        "HOBBES_DISPATCH" => {
            // Dispatch itself is metadata-only; the dispatched work stays
            // gated (chat = in-app approvals with trust rules; headless =
            // fleet-held PermissionRequests; never --bare/bypass).
            match crate::todo::dispatch::handle_dispatch(
                deps,
                args_json,
                &crate::todo::dispatch::RealClaudeSpawner,
                Some(session_id),
            ) {
                Ok(msg) => (ToolCallStatus::Completed, msg),
                Err(e) => (ToolCallStatus::Error, e),
            }
        }
        "HOBBES_PLAN_DAY" => {
            let (default_capacity, meetings_count) = {
                let s = deps.settings.read();
                (
                    s.planner_daily_capacity_minutes,
                    s.planner_calendar_counts_against_capacity,
                )
            };
            handlers::handle_plan_day(
                &mut planner.write(),
                args_json,
                default_capacity,
                meetings_count,
                today,
                true,
            )
        }
        "HOBBES_TIME_BLOCK" => {
            if args_json.get("action").and_then(|v| v.as_str()) == Some("list") {
                // Read-only: a read guard, so listing doesn't re-render the planner.
                handlers::time_block_list(&planner.read(), args_json, today)
            } else {
                handlers::handle_time_block(&mut planner.write(), args_json, today, true)
            }
        }
        "HOBBES_PROJECT_UPSERT" => {
            handlers::handle_project_upsert(&mut planner.write(), args_json, today, true)
        }
        "HOBBES_PROJECT_LIST" => handlers::handle_project_list(&planner.read(), args_json),
        "HOBBES_TIME_GOALS" => {
            handlers::handle_time_goals(&mut planner.write(), args_json, today, true)
        }
        "HOBBES_AGENT_TIME" => {
            // The handler itself refuses unless this session holds the
            // agent-time lease and the grant allows it today.
            let owner = deps
                .settings
                .peek()
                .user_name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "the user".to_string());
            handlers::handle_agent_time_for(
                &mut planner.write(),
                args_json,
                session_id,
                today,
                true,
                &owner,
            )
        }
        "HOBBES_DECISIONS" => {
            let caller_name = deps
                .session_state
                .peek()
                .sessions
                .get(session_id)
                .map(|s| s.name.clone());
            // "N handled by your rules today": trust-rule hits from the gate
            // log (empty when the store is unavailable).
            let rule_hits = Some(crate::todo::measures::routing_rule_hits_on(
                &crate::context::trust_store::recent(500),
                today,
            ));
            let outcome = handlers::handle_decisions(
                &mut planner.write(),
                args_json,
                caller_name.as_deref(),
                rule_hits,
                true,
            );
            let mut response = outcome.response;
            if let Some(entry) = outcome.deliver {
                response.push('\n');
                response.push_str(&deliver_decision(deps, &entry));
            }
            (outcome.status, response)
        }
        "HOBBES_CALENDAR_LIST" => {
            // Read-only over the calendar cache — no planner mutation, so no
            // state/persist. Subscription roster and sync errors are resolved
            // here at the edge; the handler and its formatter stay pure over
            // what they're given.
            let subscriptions = deps.settings.read().planner_calendar_subscriptions.clone();
            let sync_errors: Vec<(String, String)> = subscriptions
                .iter()
                .filter(|s| s.enabled)
                .filter_map(|s| {
                    crate::todo::calendar_sync::load_sync_state(&s.id)
                        .last_error
                        .map(|e| (s.name.clone(), e))
                })
                .collect();
            handlers::handle_calendar_list(args_json, &subscriptions, &sync_errors, today)
        }
        other => (
            ToolCallStatus::Error,
            format!(
                "Planner tool '{}' matched is_planner_tool but has no handler. \
                This is a Hobbes bug — please report it.",
                other
            ),
        ),
    }
}

/// Hand a resolved decision back to its worker, through whatever channel
/// exists, and record how it went (`lanes::record_delivery`).
///
/// - A Hobbes chat worker (the linked session is a chat): the answer is
///   queued as a user message to that session (`CHAT_QUEUE`); it sends when
///   that tab is next active.
/// - A headless Claude Code run: the fleet has no input channel into a
///   running or finished `claude -p`, so the answer is recorded on the to-do
///   and surfaced in its progress line, and the to-do returns to `Queued`
///   for a resume.
fn deliver_decision(
    deps: BuiltinToolCtx,
    entry: &crate::todo::model::ResolvedDecision,
) -> String {
    use crate::todo::model::DecisionDelivery;
    let mut planner = deps.planner;
    let linked = planner
        .peek()
        .todo(&entry.todo_id)
        .and_then(|t| t.linked_fleet_session.clone());
    let is_chat = |sid: &str| {
        deps.session_state.peek().sessions.contains_key(sid)
            || crate::session_store::contains(sid)
            || crate::fleet::shared()
                .snapshot()
                .sessions
                .get(sid)
                .is_some_and(|r| r.origin == crate::fleet::FleetOrigin::Hobbes)
    };
    let (delivery, msg) = match linked.as_deref() {
        Some(sid) if is_chat(sid) => {
            crate::components::chat_queue::queue_push(
                &mut crate::components::chat_queue::CHAT_QUEUE.write(),
                sid,
                crate::components::chat_queue::QueuedMessage::new(
                    crate::todo::lanes::answer_message(entry),
                    vec![],
                    crate::components::chat_queue::QueueOrigin::Unattended,
                ),
            );
            crate::components::chat_queue::request_drain();
            (
                DecisionDelivery::ChatQueued { session_id: sid.to_string() },
                "Handed back to the worker's chat as a message; it sends when that tab is next \
                 active."
                    .to_string(),
            )
        }
        Some(_) => (
            DecisionDelivery::NotDelivered {
                reason: "the worker is a headless Claude Code run; the fleet has no channel to \
                         send it input"
                    .into(),
            },
            "Not delivered: this worker is a headless Claude Code run and the fleet has no \
             channel to send it input. The answer is recorded on the to-do (shown in its \
             progress) and the to-do is back in the queue — re-dispatch it to continue with \
             the answer."
                .to_string(),
        ),
        None => (
            DecisionDelivery::NotDelivered { reason: "no worker is linked to this to-do".into() },
            "Not delivered: no worker is linked to this to-do. The answer is recorded on it; \
             dispatch it to continue."
                .to_string(),
        ),
    };
    let updated = crate::todo::lanes::record_delivery(
        &mut planner.write(),
        &entry.id,
        delivery,
        chrono::Utc::now(),
    );
    if let Some(d) = updated {
        if let Err(e) = crate::todo::store::save_resolved_decision(&d) {
            tracing::error!("Failed to persist decision delivery {}: {}", d.id, e);
        }
    }
    if let Some(t) = planner.peek().todo(&entry.todo_id) {
        if let Err(e) = crate::todo::store::save_todo(t) {
            tracing::error!("Failed to persist todo {}: {}", t.id, e);
        }
    }
    msg
}

/// The model-invocation path for skills: execute the skill (capability
/// registration only), persist its payload into `session.loaded_skills` so it
/// stays in system context for later turns, and return the instruction manual as
/// the tool result.
async fn invoke_skill(
    deps: BuiltinToolCtx,
    args_json: &serde_json::Value,
    session_id: &str,
    profile_id: Option<&String>,
    user_approved: bool,
    origin: Option<crate::session::TurnOrigin>,
) -> (ToolCallStatus, String) {
    let mut session_state = deps.session_state;

    let skill_name = args_json
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let arguments = args_json
        .get("arguments")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let skill_opt = deps.skill_registry.read().get_skill(&skill_name);
    let skill = match skill_opt {
        None => {
            return (
                ToolCallStatus::Error,
                format!(
                    "Skill '{}' not found. Only skills listed under available_skills in your system context can be invoked.",
                    skill_name
                ),
            );
        }
        Some(skill) if skill.metadata.disable_model_invocation => {
            return (
                ToolCallStatus::Error,
                format!(
                    "Skill '{}' has model invocation disabled. The user must invoke it themselves with /{}.",
                    skill_name, skill_name
                ),
            );
        }
        Some(skill) => skill,
    };

    // The streaming path parks calls that need approval before dispatching
    // (`skill_invoke_needs_approval`), so reaching a non-Allowed skill here
    // means a path skipped that step — refuse rather than load unapproved.
    // A skill already loaded this session stays reloadable even if it was
    // switched Off meanwhile; once unloaded, Off means it cannot come back.
    let already_loaded = session_state
        .read()
        .sessions
        .get(session_id)
        .is_some_and(|s| s.loaded_skills.contains_key(&skill.metadata.name));
    if !already_loaded {
        let status = deps
            .permission_manager
            .read()
            .check_skill_permission(&skill.metadata.name, SkillInvoker::Model);
        match status {
            PermissionStatus::Denied(reason) => {
                return (
                    ToolCallStatus::Error,
                    format!("Skill '{}': {}", skill_name, reason),
                );
            }
            PermissionStatus::RequiresPrompt if !user_approved => {
                return (
                    ToolCallStatus::Error,
                    format!(
                        "Skill '{}' needs the user's approval before it can be loaded. Ask them to run /{} themselves or enable the skill in Settings → Permissions.",
                        skill_name, skill_name
                    ),
                );
            }
            _ => {}
        }
    }

    let mut skill_call = crate::components::shared::SkillCall {
        execution_id: uuid::Uuid::new_v4().to_string(),
        skill_name: skill.metadata.name.clone(),
        arguments,
        status: crate::components::shared::SkillCallStatus::Running,
        response: String::new(),
        instructions: skill.instructions.clone(),
        path: skill.path.clone(),
        has_scripts: !skill.scripts.is_empty(),
        raw_output: None,
        profile_color: {
            let settings_read = deps.settings.read();
            crate::components::shared::resolve_profile_color(profile_id, &settings_read)
        },
        origin,
    };

    // Use the reactively-synced McpContext signal
    // (P-001: never get_mcp_context().await mid-turn)
    let mcp_context = {
        let mut ctx = deps.mcp_context.read().clone();
        ctx.enrich_from_settings(&deps.settings.read());
        ctx
    };

    match crate::skills::execute_skill(&mut skill_call, Some(&mcp_context)).await {
        Ok(result) => {
            if result.status == crate::components::shared::SkillCallStatus::Completed {
                {
                    let mut state = session_state.write();
                    if let Some(session) = state.sessions.get_mut(session_id) {
                        session
                            .loaded_skills
                            .insert(skill_call.skill_name.clone(), result.output.clone());
                    }
                }
                crate::session_events::log_event(
                    session_id,
                    crate::session_events::SessionEvent::SkillLoaded {
                        name: skill_call.skill_name.clone(),
                        payload: result.output.clone(),
                    },
                );
                tracing::info!(
                    "Model invoked skill '{}' — persisted into session.loaded_skills",
                    skill_call.skill_name
                );
                (ToolCallStatus::Completed, result.output)
            } else {
                (ToolCallStatus::Error, result.output)
            }
        }
        Err(e) => (
            ToolCallStatus::Error,
            format!("Skill invocation failed: {}", e),
        ),
    }
}

/// Drop `name` from the session's loaded skills. `Err` carries the model-facing
/// explanation (with what *is* loaded, so it can correct itself).
fn remove_loaded_skill(
    state: &mut SessionState,
    session_id: &str,
    name: &str,
) -> Result<(), String> {
    let Some(session) = state.sessions.get_mut(session_id) else {
        return Err("Session not found.".to_string());
    };
    if session.loaded_skills.remove(name).is_some() {
        return Ok(());
    }
    let mut loaded: Vec<&str> = session.loaded_skills.keys().map(String::as_str).collect();
    loaded.sort_unstable();
    Err(format!(
        "Skill '{}' is not loaded. Currently loaded skills: [{}].",
        name,
        loaded.join(", ")
    ))
}

/// The model-unload path — same effect and journal event as the user's
/// `/unload` (SkillUnloaded, which session replay applies), minus the
/// confirmation chat bubble: the tool result is the confirmation.
fn unload_skill(
    deps: BuiltinToolCtx,
    args_json: &serde_json::Value,
    session_id: &str,
) -> (ToolCallStatus, String) {
    let mut session_state = deps.session_state;
    let name = args_json
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let result = remove_loaded_skill(&mut session_state.write(), session_id, &name);
    match result {
        Ok(()) => {
            crate::session_events::log_event(
                session_id,
                crate::session_events::SessionEvent::SkillUnloaded { name: name.clone() },
            );
            tracing::info!("Model unloaded skill '{}' from session.loaded_skills", name);
            (
                ToolCallStatus::Completed,
                format!("Unloaded skill '{}' from session context.", name),
            )
        }
        Err(msg) => (ToolCallStatus::Error, msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Trust follows the turn (the Hobbes session hosts both kinds) ──

    fn call(tool: &str) -> ToolCall {
        // As a connector builds it from the model's output: no origin.
        ToolCall::new("hobbes-core".into(), tool.into(), serde_json::json!({}), None, None)
    }

    #[test]
    fn the_stream_path_gates_by_the_turn_s_stamped_origin() {
        use crate::session::TurnOrigin;
        let mut dom = VirtualDom::new(|| {
            let ctx = crate::todo::dispatch::tests::test_ctx_with(
                crate::todo::PlannerState::default(),
                crate::settings::Settings::default(),
            );
            crate::system_sessions::set_current("gate-hobbes");
            let gate = |origin: TurnOrigin, tool: &str| {
                let mut tc = call(tool);
                assert_eq!(tc.origin, None, "the connector never sets an origin");
                // Whatever the call claims, the stream stamps the turn's.
                tc.origin = Some(if origin == TurnOrigin::User { TurnOrigin::Heartbeat } else { TurnOrigin::User });
                stamp_turn_origin(&mut tc, origin);
                assert_eq!(tc.origin, Some(origin));
                scope_gates(ctx, &tc, &serde_json::json!({}), "gate-hobbes", false)
            };
            // A Heartbeat wake's turn: the strict, unattended rules.
            assert!(matches!(gate(TurnOrigin::Heartbeat, "HOBBES_TODO_CREATE"), AgentTimeGate::Refuse(_)));
            // An outside tool: the normal permission flow, as on a typed turn.
            assert_eq!(gate(TurnOrigin::Heartbeat, "gmail_send_email"), AgentTimeGate::Proceed);
            assert_eq!(gate(TurnOrigin::Heartbeat, "HOBBES_PROJECT_MERGE"), AgentTimeGate::ForceApproval);
            assert_eq!(gate(TurnOrigin::Heartbeat, "HOBBES_TODO_LIST"), AgentTimeGate::Proceed);
            // The person's turn in the same session: the normal flow (the
            // permission system and the cross-company hold still apply).
            assert_eq!(gate(TurnOrigin::User, "HOBBES_TODO_CREATE"), AgentTimeGate::Proceed);
            assert_eq!(gate(TurnOrigin::User, "gmail_send_email"), AgentTimeGate::Proceed);
            // An unstamped legacy call: strict in a system session, normal
            // in an ordinary chat.
            assert!(matches!(
                scope_gates(ctx, &call("HOBBES_TODO_CREATE"), &serde_json::json!({}), "gate-hobbes", false),
                AgentTimeGate::Refuse(_)
            ));
            assert_eq!(
                scope_gates(ctx, &call("HOBBES_TODO_CREATE"), &serde_json::json!({}), "an-ordinary-chat", false),
                AgentTimeGate::Proceed
            );
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    #[test]
    fn a_skill_continuation_keeps_the_raising_turn_s_origin() {
        use crate::components::shared::{MessageContent, SkillCall};
        use crate::session::TurnOrigin;
        let mut state = SessionState::default();
        let id = state.create_session_raw(None);
        let s = state.sessions.get_mut(&id).unwrap();
        // A wake's turn raised a skill held for approval ...
        let held = SkillCall { origin: Some(TurnOrigin::Heartbeat), ..Default::default() };
        let mut m = crate::voice::session::transcript_message(false, "x");
        m.content = MessageContent::SkillPermissionRequest(held);
        s.messages.push(m);
        // ... and something else set the session's turn to the person's
        // since (a /unload, a leaked origin): the continuation after the
        // approval still runs under the wake's rules.
        s.turn_origin = TurnOrigin::User;
        assert_eq!(crate::components::chat::raising_turn_origin(s), TurnOrigin::Heartbeat);
        // Nothing stamped: the session's recorded turn.
        s.messages.clear();
        assert_eq!(crate::components::chat::raising_turn_origin(s), TurnOrigin::User);
    }

    #[test]
    fn a_no_tools_continuation_runs_under_the_approved_skill_s_origin() {
        use crate::components::chat::no_tools_continuation_origin;
        use crate::components::shared::{MessageContent, SkillCall};
        use crate::session::TurnOrigin;
        let mut state = SessionState::default();
        let id = state.create_session_raw(None);
        let s = state.sessions.get_mut(&id).unwrap();
        let mut skill = crate::voice::session::transcript_message(false, "x");
        skill.content = MessageContent::SkillCall(SkillCall { origin: Some(TurnOrigin::Heartbeat), ..Default::default() });
        s.messages.push(skill);
        // A newer turn of the person's, stamped User.
        let mut mine = call("HOBBES_TODO_LIST");
        stamp_turn_origin(&mut mine, TurnOrigin::User);
        let mut m = crate::voice::session::transcript_message(false, "x");
        m.content = MessageContent::ToolCall(mine);
        s.messages.push(m);
        use crate::components::continuation_controller::{record_approval_origin, ApprovalKey};
        // The wake's skill, approved now: its own origin, not the newest turn's.
        record_approval_origin(&id, ApprovalKey::Message(uuid::Uuid::new_v4()), TurnOrigin::Heartbeat);
        assert_eq!(no_tools_continuation_origin(&id, Some(s)), TurnOrigin::Heartbeat);
        // ... and an "analyse now" while it waited doesn't loosen it.
        record_approval_origin(&id, ApprovalKey::Message(uuid::Uuid::new_v4()), TurnOrigin::Heartbeat);
        record_approval_origin(&id, ApprovalKey::AnalyseNow, TurnOrigin::User);
        assert_eq!(no_tools_continuation_origin(&id, Some(s)), TurnOrigin::Heartbeat);
        // Taken once: an "analyse now" from the person after a wake is theirs.
        s.messages.reverse(); // newest stamp is now the wake's
        record_approval_origin(&id, ApprovalKey::AnalyseNow, TurnOrigin::User);
        assert_eq!(no_tools_continuation_origin(&id, Some(s)), TurnOrigin::User);
        // Nothing handed over (legacy, unstamped skill): the scan decides.
        assert_eq!(no_tools_continuation_origin(&id, Some(s)), TurnOrigin::Heartbeat);
        s.messages.reverse();
        assert_eq!(no_tools_continuation_origin(&id, Some(s)), TurnOrigin::User);
    }

    #[test]
    fn a_tools_resume_consumes_recorded_approval_origins() {
        use crate::components::continuation_controller::{record_approval_origin, ApprovalKey};
        use crate::session::TurnOrigin;
        let id = "tools-resume-consumes";
        // A skill approval recorded, but the resume found tool calls to run.
        record_approval_origin(id, ApprovalKey::Message(uuid::Uuid::new_v4()), TurnOrigin::Heartbeat);
        let mut mine = call("HOBBES_TODO_LIST");
        stamp_turn_origin(&mut mine, TurnOrigin::User);
        // The strict side wins for this continuation ...
        assert_eq!(crate::components::chat::tools_resume_origin([&mine], id), TurnOrigin::Heartbeat);
        // ... and nothing is left for a later, unstamped legacy skill to pick up.
        let mut legacy = SessionState::default();
        let sid = legacy.create_session_raw(None);
        assert_eq!(crate::components::chat::no_tools_continuation_origin(id, legacy.sessions.get(&sid)), TurnOrigin::User);
    }

    #[test]
    fn a_resumed_approval_keeps_its_turn_s_origin() {
        use crate::components::shared::MessageContent;
        use crate::session::TurnOrigin;
        let mut dom = VirtualDom::new(|| {
            let ctx = crate::todo::dispatch::tests::test_ctx_with(
                crate::todo::PlannerState::default(),
                crate::settings::Settings::default(),
            );
            crate::system_sessions::set_current("resume-hobbes");
            // A wake's call held for approval, as the stream path stored it.
            let mut held = call("gmail_send_email");
            stamp_turn_origin(&mut held, TurnOrigin::Heartbeat);
            let stored = MessageContent::PermissionRequest(held);
            // It survives the save / journal round trip ...
            let stored: MessageContent = serde_json::from_value(serde_json::to_value(&stored).unwrap()).unwrap();
            // ... and Approve flips it back to a running call, stamp intact.
            let MessageContent::PermissionRequest(tc) = stored else { panic!("a held call") };
            let approved = MessageContent::ToolCall(tc);
            let MessageContent::ToolCall(resumed) = &approved else { unreachable!() };
            assert_eq!(resumed.origin, Some(TurnOrigin::Heartbeat));
            // The person typed in the tab while it waited: the session's
            // current turn is theirs, but the resume reads the call's stamp.
            assert_eq!(
                crate::components::chat::resumed_turn_origin([resumed], "resume-hobbes"),
                TurnOrigin::Heartbeat
            );
            // The approval lets the held outside effect run ...
            assert_eq!(
                scope_gates(ctx, resumed, &serde_json::json!({}), "resume-hobbes", true),
                AgentTimeGate::Proceed
            );
            // ... but a call the Heartbeat may never make stays refused,
            // approved or not.
            let mut denied = call("HOBBES_TODO_CREATE");
            stamp_turn_origin(&mut denied, TurnOrigin::Heartbeat);
            assert!(matches!(
                scope_gates(ctx, &denied, &serde_json::json!({}), "resume-hobbes", true),
                AgentTimeGate::Refuse(_)
            ));
            // The person's own held call resumes under the normal rules.
            let mut mine = call("HOBBES_TODO_CREATE");
            stamp_turn_origin(&mut mine, TurnOrigin::User);
            assert_eq!(crate::components::chat::resumed_turn_origin([&mine], "resume-hobbes"), TurnOrigin::User);
            assert_eq!(scope_gates(ctx, &mine, &serde_json::json!({}), "resume-hobbes", true), AgentTimeGate::Proceed);
            // Mixed: the strict side wins for the continuation.
            assert_eq!(
                crate::components::chat::resumed_turn_origin([&mine, resumed], "resume-hobbes"),
                TurnOrigin::Heartbeat
            );
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    // ── The Hobbes tab reading other tabs (hobbes_tabs) ──

    fn read_tabs_settings(on: bool) -> Settings {
        let mut settings = Settings { hobbes_read_tabs: on, ..Default::default() };
        for (id, name) in [("cm", "Clearmirror"), ("pg", "Puget")] {
            settings.composio_profiles.push(crate::settings::ComposioProfile {
                id: id.into(),
                name: name.into(),
                ..Default::default()
            });
        }
        settings.active_composio_profile = Some("cm".into());
        settings
    }

    /// The setting gate on both tool-call paths (stream: `user_approved`
    /// false; approval resume: true), for typed and unattended turns, the
    /// "always" switch, revoking, and refusal outside the Hobbes tab; then
    /// dispatch end to end, which re-checks the gate and carries the read
    /// tab's companies into the Hobbes session.
    #[test]
    fn tab_reads_follow_the_setting_on_both_paths_and_only_in_hobbes() {
        use crate::session::TurnOrigin;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut dom = VirtualDom::new(|| {
            let ctx = crate::todo::dispatch::tests::test_ctx_with(
                crate::todo::PlannerState::default(),
                read_tabs_settings(false),
            );
            let (hobbes, puget, other) = {
                let mut state = ctx.session_state.clone();
                let mut state = state.write();
                let hobbes = state.create_session_raw(Some("cm".into()));
                let puget = state.create_session_raw(Some("pg".into()));
                let other = state.create_session_raw(None);
                let mut m = crate::voice::session::transcript_message(true, "PUGET-SECRET plan");
                m.author = "User".into();
                state.sessions.get_mut(&puget).unwrap().messages.push(m);
                (hobbes, puget, other)
            };
            crate::system_sessions::set_current(&hobbes);
            let args = serde_json::json!({ "session_id": puget });
            let stamped = |tool: &str, origin: TurnOrigin| {
                let mut tc = ToolCall::new("hobbes-core".into(), tool.into(), args.clone(), None, None);
                stamp_turn_origin(&mut tc, origin);
                tc
            };
            let gate = |tool: &str, origin: TurnOrigin, sid: &str, approved: bool| {
                scope_gates(ctx, &stamped(tool, origin), &args, sid, approved)
            };
            for tool in [crate::hobbes_tabs::TAB_LIST, crate::hobbes_tabs::TAB_READ] {
                for origin in [TurnOrigin::User, TurnOrigin::Heartbeat] {
                    // Off: held for the person on the stream path (an
                    // unattended turn too: never a silent read) ...
                    assert_eq!(gate(tool, origin, &hobbes, false), AgentTimeGate::ForceApproval, "{tool} {origin:?}");
                    // ... and runs once approved (allow once, resume path).
                    assert_eq!(gate(tool, origin, &hobbes, true), AgentTimeGate::Proceed, "{tool} {origin:?}");
                    // Never outside the Hobbes tab, approved or not.
                    assert!(matches!(gate(tool, origin, &other, false), AgentTimeGate::Refuse(_)));
                    assert!(matches!(gate(tool, origin, &other, true), AgentTimeGate::Refuse(_)));
                }
            }
            // Not held by anything else: no always-ask, no skill approval.
            assert!(!builtin_needs_approval(ctx, &stamped(crate::hobbes_tabs::TAB_READ, TurnOrigin::User), &args, &hobbes));

            let handle = tokio::runtime::Handle::current();
            let run = |tc: &ToolCall, sid: &str, approved: bool| {
                handle.block_on(dispatch_builtin_tool(ctx, tc, &args, sid, None, approved)).expect("a built-in")
            };
            let read = stamped(crate::hobbes_tabs::TAB_READ, TurnOrigin::User);
            // The call's message, as the stream path stores it.
            {
                let mut m = crate::voice::session::transcript_message(false, "x");
                m.content = crate::components::shared::MessageContent::ToolCall(read.clone());
                ctx.session_state.clone().write().sessions.get_mut(&hobbes).unwrap().messages.push(m);
            }
            let stamped_sources = || {
                ctx.session_state.peek().sessions[&hobbes]
                    .messages
                    .iter()
                    .find_map(|m| match &m.content {
                        crate::components::shared::MessageContent::ToolCall(tc) if tc.execution_id == read.execution_id => {
                            Some(tc.read_sources.clone())
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            // Dispatch re-checks: unapproved with the setting off reads nothing.
            let out = run(&read, &hobbes, false);
            assert_eq!(out.status, ToolCallStatus::Error);
            assert!(!out.response.contains("PUGET-SECRET"));
            assert!(stamped_sources().is_empty());
            // Outside the Hobbes tab: refused even "approved".
            let out = run(&read, &other, true);
            assert_eq!(out.status, ToolCallStatus::Error);
            assert_eq!(out.response, crate::hobbes_tabs::NOT_HOBBES_REFUSAL);
            // Allow once: reads, and the Puget tab's company is now in play.
            let out = run(&read, &hobbes, true);
            assert_eq!(out.status, ToolCallStatus::Completed, "{}", out.response);
            assert!(out.response.contains("PUGET-SECRET"));
            assert!(out.persist);
            // Stamped on the read's own call; once the call site marks it
            // done, the hold counts it for as long as the message stays.
            assert_eq!(stamped_sources(), ["pg"]);
            {
                let mut state = ctx.session_state.clone();
                let mut state = state.write();
                for m in &mut state.sessions.get_mut(&hobbes).unwrap().messages {
                    if let crate::components::shared::MessageContent::ToolCall(tc) = &mut m.content {
                        tc.status = ToolCallStatus::Completed;
                    }
                }
            }
            let later = chrono::Utc::now() + chrono::Duration::days(1);
            let settings = ctx.settings.peek().clone();
            assert!(crate::mcp::manager::profile_reach::session_read_profiles(
                &settings,
                &ctx.session_state.peek().sessions[&hobbes],
                later
            )
            .contains("pg"));
            assert!(ctx.session_state.peek().sessions[&hobbes].carried_reads.is_empty());
            // Reading the Hobbes tab itself is refused.
            let own = serde_json::json!({ "session_id": hobbes });
            let out = handle.block_on(dispatch_builtin_tool(ctx, &read, &own, &hobbes, None, true)).unwrap();
            assert_eq!(out.status, ToolCallStatus::Error);
            // The listing never includes the Hobbes tab or message text; its
            // titles carry the other company's home for the read window.
            let list = stamped(crate::hobbes_tabs::TAB_LIST, TurnOrigin::User);
            let out = handle.block_on(dispatch_builtin_tool(ctx, &list, &serde_json::json!({}), &hobbes, None, true)).unwrap();
            assert_eq!(out.status, ToolCallStatus::Completed, "{}", out.response);
            assert!(out.response.contains(&puget) && out.response.contains(&other));
            assert!(!out.response.contains(&hobbes));
            assert!(!out.response.contains("PUGET-SECRET"));
            let carried: Vec<String> =
                ctx.session_state.peek().sessions[&hobbes].carried_reads.iter().map(|r| r.profile_id.clone()).collect();
            assert_eq!(carried, ["pg"]);

            // "Always" turns the setting on: both paths and both origins run.
            assert!(crate::hobbes_tabs::allow_always(&mut ctx.settings.clone().write()));
            for origin in [TurnOrigin::User, TurnOrigin::Heartbeat] {
                assert_eq!(gate(crate::hobbes_tabs::TAB_READ, origin, &hobbes, false), AgentTimeGate::Proceed);
                assert_eq!(gate(crate::hobbes_tabs::TAB_READ, origin, &hobbes, true), AgentTimeGate::Proceed);
                assert!(matches!(gate(crate::hobbes_tabs::TAB_READ, origin, &other, false), AgentTimeGate::Refuse(_)));
            }
            assert_eq!(run(&read, &hobbes, false).status, ToolCallStatus::Completed);
            // Revoked in Settings: the next call asks again.
            ctx.settings.clone().write().hobbes_read_tabs = false;
            assert_eq!(gate(crate::hobbes_tabs::TAB_READ, TurnOrigin::Heartbeat, &hobbes, false), AgentTimeGate::ForceApproval);
            assert_eq!(run(&read, &hobbes, false).status, ToolCallStatus::Error);
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    /// HOBBES_TAB_SEND on both tool-call paths: refused outside Hobbes, with
    /// the setting off, and in a turn nobody started (unattended or
    /// unstamped), approved or not; never held for approval; then dispatch
    /// end to end: target checks, delivery into the pinned tab, and a wait
    /// that ends as soon as its own call is no longer running (Stop).
    #[test]
    fn tab_sends_run_only_in_a_persons_turn_in_hobbes() {
        use crate::session::TurnOrigin;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut dom = VirtualDom::new(|| {
            let ctx = crate::todo::dispatch::tests::test_ctx_with(crate::todo::PlannerState::default(), Settings::default());
            let (hobbes, tab) = {
                let mut state = ctx.session_state;
                let mut state = state.write();
                (state.create_session_raw(None), state.create_session_raw(None))
            };
            crate::system_sessions::set_current(&hobbes);
            crate::components::chat_queue::CHAT_QUEUE.write().clear();
            let send = crate::hobbes_tabs::TAB_SEND;
            let mut settings = ctx.settings;
            let args = serde_json::json!({ "session_id": "current", "message": "rerun the tests", "wait": false });
            let call = |origin: Option<TurnOrigin>| {
                let mut tc = ToolCall::new("hobbes-core".into(), send.into(), args.clone(), None, None);
                if let Some(o) = origin {
                    stamp_turn_origin(&mut tc, o);
                }
                tc.target_session_id = Some(tab.clone());
                tc
            };
            let gate = |origin: Option<TurnOrigin>, sid: &str, approved: bool| scope_gates(ctx, &call(origin), &args, sid, approved);
            for approved in [false, true] {
                // The person's turn, typed or spoken: proceeds, never held.
                assert_eq!(gate(Some(TurnOrigin::User), &hobbes, approved), AgentTimeGate::Proceed);
                assert_eq!(gate(Some(TurnOrigin::Voice), &hobbes, approved), AgentTimeGate::Proceed);
                // Nobody started it: refused with the send gate's own words.
                for origin in [Some(TurnOrigin::Heartbeat), None] {
                    assert_eq!(
                        gate(origin, &hobbes, approved),
                        AgentTimeGate::Refuse(crate::hobbes_tabs::SEND_UNATTENDED.to_string()),
                        "{origin:?}"
                    );
                }
                // Outside the Hobbes tab.
                assert_eq!(
                    gate(Some(TurnOrigin::User), &tab, approved),
                    AgentTimeGate::Refuse(crate::hobbes_tabs::SEND_NOT_HOBBES.to_string())
                );
            }
            assert!(!builtin_needs_approval(ctx, &call(Some(TurnOrigin::User)), &args, &hobbes));
            // Off in Settings.
            settings.write().hobbes_send_to_tabs = false;
            assert_eq!(
                gate(Some(TurnOrigin::User), &hobbes, false),
                AgentTimeGate::Refuse(crate::hobbes_tabs::SEND_OFF.to_string())
            );
            let handle = tokio::runtime::Handle::current();
            let run = |tc: &ToolCall, a: &serde_json::Value, sid: &str| {
                handle.block_on(dispatch_builtin_tool(ctx, tc, a, sid, None, false)).expect("a built-in")
            };
            // Dispatch re-checks the gate.
            let out = run(&call(Some(TurnOrigin::User)), &args, &hobbes);
            assert_eq!((out.status, out.response.as_str()), (ToolCallStatus::Error, crate::hobbes_tabs::SEND_OFF));
            settings.write().hobbes_send_to_tabs = true;
            // Into the Hobbes tab itself, or a tab that isn't open: refused.
            let mut own = call(Some(TurnOrigin::User));
            own.target_session_id = Some(hobbes.clone());
            assert!(run(&own, &args, &hobbes).response.contains("Hobbes tab itself"));
            let mut closed = call(Some(TurnOrigin::User));
            closed.target_session_id = Some("not-open".into());
            assert!(run(&closed, &args, &hobbes).response.contains("No open tab"));
            // Pinned "current", no wait: delivered into that tab at once.
            let out = run(&call(Some(TurnOrigin::User)), &args, &hobbes);
            assert_eq!(out.status, ToolCallStatus::Completed, "{}", out.response);
            assert!(out.response.starts_with("Sent to the tab"), "{}", out.response);
            assert!(out.persist);
            assert_eq!(crate::components::chat_queue::CHAT_QUEUE.peek().get(&tab).map(|q| q.len()), Some(1));
            // Waiting, with this call not running in the Hobbes session (as
            // after a Stop): the wait ends on its first poll.
            let waiting = serde_json::json!({ "session_id": "current", "message": "and the lints" });
            let out = run(&call(Some(TurnOrigin::User)), &waiting, &hobbes);
            assert_eq!(out.status, ToolCallStatus::Error);
            assert!(out.response.starts_with("Cancelled: Stopped by you."), "{}", out.response);
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    #[test]
    fn unload_removes_only_the_named_skill() {
        let mut state = SessionState::default();
        let id = state.create_session_raw(None);
        {
            let s = state.sessions.get_mut(&id).unwrap();
            s.loaded_skills.insert("news".into(), "{}".into());
            s.loaded_skills.insert("timestamp".into(), "{}".into());
        }
        assert!(remove_loaded_skill(&mut state, &id, "news").is_ok());
        let s = state.sessions.get(&id).unwrap();
        assert!(!s.loaded_skills.contains_key("news"));
        assert!(s.loaded_skills.contains_key("timestamp"));
    }

    #[test]
    fn unload_of_unloaded_skill_errors_and_lists_loaded() {
        let mut state = SessionState::default();
        let id = state.create_session_raw(None);
        state
            .sessions
            .get_mut(&id)
            .unwrap()
            .loaded_skills
            .insert("timestamp".into(), "{}".into());
        let err = remove_loaded_skill(&mut state, &id, "news").unwrap_err();
        assert!(err.contains("'news' is not loaded"), "{err}");
        assert!(err.contains("[timestamp]"), "{err}");
        assert!(remove_loaded_skill(&mut state, "missing-session", "news").is_err());
    }

    /// Guards the drift that caused the original bug: a tool advertised by
    /// `CoreClient` but missing from `BUILTIN_TOOLS` reaches `NativeCore` and
    /// fails as an unintercepted call.
    #[test]
    fn every_core_client_tool_is_dispatchable() {
        let relay = crate::mcp::core_client::CoreClient::relay_tools();
        let tabs = crate::mcp::core_client::CoreClient::tab_tools();
        for tool in crate::mcp::core_client::CoreClient::new().list_tools().into_iter().chain(relay).chain(tabs) {
            assert!(
                is_builtin_tool(&tool.name),
                "CoreClient advertises '{}' but BUILTIN_TOOLS does not list it — \
                 it would fail as an unintercepted NativeCore call",
                tool.name
            );
        }
    }

    /// Same drift guard for the planner: a tool advertised by `PlannerClient`
    /// but not dispatchable here reaches `NativePlanner` and fails.
    #[test]
    fn every_planner_client_tool_is_dispatchable() {
        for tool in crate::mcp::planner_client::PlannerClient::new().list_tools() {
            assert!(
                is_builtin_tool(&tool.name),
                "PlannerClient advertises '{}' but BUILTIN_TOOLS does not list it — \
                 it would fail as an unintercepted NativePlanner call",
                tool.name
            );
            assert!(
                is_planner_tool(&tool.name),
                "'{}' is advertised by PlannerClient but is_planner_tool() misses it — \
                 it would dodge the planner_enabled gate and the disabled-tool filter",
                tool.name
            );
        }
    }

    /// HOBBES_AGENT_TIME is dispatchable and planner-gated, but never
    /// advertised by `list_tools` — ordinary chats must not see it.
    #[test]
    fn agent_time_tool_is_dispatchable_but_withheld() {
        let listed: Vec<String> = crate::mcp::planner_client::PlannerClient::new()
            .list_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for tool in crate::mcp::planner_client::PlannerClient::agent_time_tools() {
            assert!(is_builtin_tool(&tool.name));
            assert!(is_planner_tool(&tool.name));
            assert!(is_agent_time_tool(&tool.name));
            assert!(!listed.contains(&tool.name.to_string()), "{} must not be in list_tools", tool.name);
        }
        let mut planner = crate::todo::PlannerState::default();
        assert!(!agent_time_tool_visible(&planner, "chat"));
        planner.agent_time_lease = Some(crate::todo::agent_time::AgentTimeLease {
            chat_session_id: "chat".into(),
            opened_at: chrono::Utc::now(),
        });
        assert!(agent_time_tool_visible(&planner, "chat"));
        assert!(!agent_time_tool_visible(&planner, "other"));
    }

    fn two_projects() -> crate::todo::PlannerState {
        let mut planner = crate::todo::PlannerState::default();
        for (id, title) in [("keep", "Hobbes"), ("dup", "cai-hobbes"), ("other", "Taxes")] {
            planner.projects.push(crate::todo::model::Project {
                id: id.into(),
                title: title.into(),
                notes: String::new(),
                area_id: None,
                status: crate::todo::model::TodoStatus::Open,
                deadline: None,
                sort_order: 0.0,
                path: None,
                aliases: Vec::new(),
                distinct_from: Vec::new(),
                created_at: chrono::Utc::now(),
                updated_at: chrono::Utc::now(),
            });
        }
        let mut t = crate::todo::model::Todo::new("ship it", 0.0);
        t.project_id = Some("dup".into());
        planner.todos.push(t);
        planner
    }

    /// HOBBES_PROJECT_MERGE is an always-ask built-in: the streaming path
    /// holds it for approval every time (no trust rule or always-allow can
    /// skip that), and dispatch refuses it without the approval.
    #[test]
    fn project_merge_always_asks_and_refuses_unapproved() {
        assert!(always_asks("HOBBES_PROJECT_MERGE"));
        assert!(is_builtin_tool("HOBBES_PROJECT_MERGE"));
        assert!(is_planner_tool("HOBBES_PROJECT_MERGE"));
        for t in ["HOBBES_PROJECT_LIST", "HOBBES_PROJECT_UPSERT", "HOBBES_TODO_CREATE"] {
            assert!(!always_asks(t), "{t}");
        }

        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut dom = dioxus::prelude::VirtualDom::new(|| {
            let ctx = crate::todo::dispatch::tests::test_ctx_with(two_projects(), Settings::default());
            let args = serde_json::json!({ "keep_id": "keep", "merge_ids": ["dup"] });
            let tc = ToolCall::new("hobbes-planner".into(), "HOBBES_PROJECT_MERGE".into(), args.clone(), None, None);
            assert!(builtin_needs_approval(ctx, &tc, &args, "chat"), "always held for approval");
            // A trust rule naming the tool changes nothing.
            ctx.settings.clone().write().permission_settings.trust_rules.push(
                crate::context::permissions::TrustRule {
                    id: "r".into(),
                    server: "hobbes-planner".into(),
                    tool: Some("HOBBES_PROJECT_MERGE".into()),
                    command_prefix: None,
                    project_id: None,
                    created_at: chrono::Utc::now(),
                },
            );
            assert!(builtin_needs_approval(ctx, &tc, &args, "chat"));

            let handle = tokio::runtime::Handle::current();
            let (status, msg) = handle.block_on(project_merge_tool(ctx, &args, false));
            assert_eq!(status, ToolCallStatus::Error);
            assert!(msg.contains("approval"), "{msg}");
            assert_eq!(ctx.planner.peek().projects.len(), 3, "nothing merged");

            let (status, msg) = handle.block_on(project_merge_tool(ctx, &args, true));
            assert_eq!(status, ToolCallStatus::Completed, "{msg}");
            assert!(msg.contains("1 to-do(s)"), "{msg}");
            let planner = ctx.planner.peek();
            assert!(!planner.projects.iter().any(|p| p.id == "dup"));
            assert_eq!(planner.todos[0].project_id.as_deref(), Some("keep"));
            drop(planner);

            // Planner off: not held (dispatch refuses it at once).
            let off = crate::todo::dispatch::tests::test_ctx_with(
                two_projects(),
                Settings { planner_enabled: false, ..Default::default() },
            );
            assert!(!builtin_needs_approval(off, &tc, &args, "chat"));
            let (status, _) = handle.block_on(project_merge_tool(off, &args, true));
            assert_eq!(status, ToolCallStatus::Error);
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    /// The release gate (`Settings::agent_time_enabled`, off by default):
    /// dispatch refuses HOBBES_DECISIONS and HOBBES_AGENT_TIME outright, and
    /// the decision queue answers again once the switch is on.
    #[test]
    fn hidden_agent_time_and_decisions_are_refused_at_dispatch() {
        assert!(is_experimental_agent_tool("HOBBES_AGENT_TIME"));
        assert!(is_experimental_agent_tool("HOBBES_DECISIONS"));
        assert!(!is_experimental_agent_tool("HOBBES_DISPATCH"));
        assert!(!is_experimental_agent_tool("HOBBES_TODO_LIST"));

        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut dom = dioxus::prelude::VirtualDom::new(|| {
            let hidden = crate::todo::dispatch::tests::test_ctx_with(
                crate::todo::PlannerState::default(),
                Settings::default(),
            );
            let list = serde_json::json!({ "action": "list" });
            for tool in ["HOBBES_DECISIONS", "HOBBES_AGENT_TIME"] {
                let (status, msg) = run_planner_tool(hidden, tool, &list, "chat");
                assert_eq!(status, ToolCallStatus::Error, "{tool}: {msg}");
                assert_eq!(msg, EXPERIMENTAL_AGENT_TOOL_REFUSAL, "{tool}");
            }
            // The rest of the planner is untouched.
            let (status, msg) = run_planner_tool(hidden, "HOBBES_TODO_LIST", &serde_json::json!({}), "chat");
            assert_eq!(status, ToolCallStatus::Completed, "{msg}");

            let on = crate::todo::dispatch::tests::test_ctx_with(
                crate::todo::PlannerState::default(),
                Settings { experimental_agent_time: true, ..Default::default() },
            );
            let (status, msg) = run_planner_tool(on, "HOBBES_DECISIONS", &list, "chat");
            assert_eq!(status, ToolCallStatus::Completed, "{msg}");
            assert!(msg.starts_with("No decisions waiting."), "{msg}");
            // HOBBES_AGENT_TIME still has its own lease check behind the gate.
            let (status, msg) =
                run_planner_tool(on, "HOBBES_AGENT_TIME", &serde_json::json!({"action": "start", "intent": "x"}), "chat");
            assert_eq!(status, ToolCallStatus::Error);
            assert_ne!(msg, EXPERIMENTAL_AGENT_TOOL_REFUSAL);
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    #[test]
    fn unknown_tools_are_not_builtin() {
        assert!(!is_builtin_tool("some_mcp_server_tool"));
        assert!(!is_builtin_tool("MCP_LOAD_SERVER_TOOLS"));
        assert!(!is_planner_tool("HOBBES_UPDATE_SCRATCHPAD"));
        assert!(!is_planner_tool("MCP_LOAD_SERVER_TOOLS"));
    }

    // ── The call risk gate (voice and unattended turns only) ──

    #[test]
    fn the_risk_gate_judges_voice_and_unattended_calls_only() {
        use crate::session::TurnOrigin;
        let mut dom = VirtualDom::new(|| {
            let ctx = crate::todo::dispatch::tests::test_ctx_with(
                crate::todo::PlannerState::default(),
                crate::settings::Settings::default(),
            );
            crate::system_sessions::set_current("risk-hobbes");
            let exec = |origin: TurnOrigin, cmd: &str| {
                let args = serde_json::json!({ "command": cmd });
                let mut tc = ToolCall::new("hobbes-terminal".into(), "HOBBES_TERMINAL_EXEC".into(), args, None, None);
                tc.risk_reason = Some("the model's own words".into());
                stamp_turn_origin(&mut tc, origin);
                assert_eq!(tc.risk_reason, None, "minting clears a carried-in reason");
                tc
            };
            let gate = |tc: &ToolCall, approved: bool| {
                let args: serde_json::Value = serde_json::from_str(&tc.arguments).unwrap();
                scope_gates(ctx, tc, &args, "risk-hobbes", approved)
            };
            let wipe = "diskutil eraseDisk APFS Untitled /dev/disk10";
            // Typed chat: byte-for-byte as before.
            assert_eq!(gate(&exec(TurnOrigin::User, wipe), false), AgentTimeGate::Proceed);
            assert_eq!(gate(&exec(TurnOrigin::User, "rm -rf <path>"), false), AgentTimeGate::Proceed);
            // Voice: safe runs into the normal flow, destructive is held
            // (then runs once approved), malformed is refused.
            assert_eq!(gate(&exec(TurnOrigin::Voice, "ls -la"), false), AgentTimeGate::Proceed);
            let held = exec(TurnOrigin::Voice, wipe);
            assert_eq!(gate(&held, false), AgentTimeGate::ForceApproval);
            assert_eq!(gate(&held, true), AgentTimeGate::Proceed);
            assert!(matches!(gate(&exec(TurnOrigin::Voice, "rm -rf <path>"), false), AgentTimeGate::Refuse(m) if m.contains("placeholder")));
            assert!(matches!(gate(&exec(TurnOrigin::Voice, "rm -rf <path>"), true), AgentTimeGate::Refuse(_)));
            // The reason the stream path stamps on the held request.
            let args = serde_json::json!({ "command": wipe });
            assert_eq!(
                risk_hold_reason(&held, &args, "risk-hobbes").as_deref(),
                Some("erases the whole disk /dev/disk10")
            );
            assert_eq!(risk_hold_reason(&exec(TurnOrigin::User, wipe), &args, "risk-hobbes"), None);
            // Unattended: composes with the Heartbeat gate, stricter wins.
            // (The Heartbeat's own scope already refuses an erase outright.)
            assert!(matches!(gate(&exec(TurnOrigin::Heartbeat, wipe), false), AgentTimeGate::Refuse(_)));
            assert!(matches!(gate(&exec(TurnOrigin::Heartbeat, "rm -rf $DIR/"), false), AgentTimeGate::Refuse(_)));
            // A Heartbeat refusal stays the Heartbeat's refusal.
            let todo = {
                let mut tc = call("HOBBES_TODO_CREATE");
                stamp_turn_origin(&mut tc, TurnOrigin::Heartbeat);
                tc
            };
            match scope_gates(ctx, &todo, &serde_json::json!({}), "risk-hobbes", false) {
                AgentTimeGate::Refuse(m) => assert!(m.contains("Heartbeat"), "{m}"),
                other => panic!("{other:?}"),
            }
            // Voice is the person's turn for everything else: no Heartbeat scope.
            let mut todo_voice = call("HOBBES_TODO_CREATE");
            stamp_turn_origin(&mut todo_voice, TurnOrigin::Voice);
            assert_eq!(scope_gates(ctx, &todo_voice, &serde_json::json!({}), "risk-hobbes", false), AgentTimeGate::Proceed);

            // A timer, relay or returned work in an ordinary chat: the
            // person's origin, but nobody present — the risk gate judges it.
            let ordinary = "risk-ordinary-tab";
            let gate_in = |tc: &ToolCall, approved: bool| {
                let args: serde_json::Value = serde_json::from_str(&tc.arguments).unwrap();
                scope_gates(ctx, tc, &args, ordinary, approved)
            };
            crate::components::chat_queue::set_turn_absent(ordinary, true);
            let absent_wipe = exec(TurnOrigin::User, wipe);
            assert_eq!(gate_in(&absent_wipe, false), AgentTimeGate::ForceApproval);
            assert_eq!(gate_in(&absent_wipe, true), AgentTimeGate::Proceed);
            assert!(matches!(gate_in(&exec(TurnOrigin::User, "rm -rf <path>"), false), AgentTimeGate::Refuse(_)));
            assert_eq!(gate_in(&exec(TurnOrigin::User, "ls -la"), false), AgentTimeGate::Proceed);
            assert_eq!(
                risk_hold_reason(&absent_wipe, &args, ordinary).as_deref(),
                Some("erases the whole disk /dev/disk10")
            );
            // The Heartbeat gate's reach is unchanged: a planner write on such
            // a turn is still the person's (no Heartbeat refusal).
            assert_eq!(scope_gates(ctx, &call("HOBBES_TODO_CREATE"), &serde_json::json!({}), ordinary, false), AgentTimeGate::Proceed);
            // The person typing again: untouched, as before.
            crate::components::chat_queue::set_turn_absent(ordinary, false);
            assert_eq!(gate_in(&exec(TurnOrigin::User, wipe), false), AgentTimeGate::Proceed);
            assert_eq!(risk_hold_reason(&exec(TurnOrigin::User, wipe), &args, ordinary), None);
            rsx! { div {} }
        });
        crate::test_support::rebuild_or_fail(&mut dom);
    }

    #[test]
    fn stricter_gate_ranks_refuse_over_hold_over_proceed() {
        let r = |m: &str| AgentTimeGate::Refuse(m.into());
        assert_eq!(stricter_gate(AgentTimeGate::Proceed, AgentTimeGate::ForceApproval), AgentTimeGate::ForceApproval);
        assert_eq!(stricter_gate(AgentTimeGate::ForceApproval, AgentTimeGate::Proceed), AgentTimeGate::ForceApproval);
        assert_eq!(stricter_gate(AgentTimeGate::ForceApproval, r("risk")), r("risk"));
        assert_eq!(stricter_gate(r("heartbeat"), r("risk")), r("heartbeat"));
        assert_eq!(stricter_gate(AgentTimeGate::Proceed, AgentTimeGate::Proceed), AgentTimeGate::Proceed);
    }

    #[test]
    fn a_voice_resume_stays_under_the_risk_gate() {
        use crate::session::TurnOrigin;
        let stamped = |o: TurnOrigin| {
            let mut tc = call("HOBBES_TERMINAL_EXEC");
            stamp_turn_origin(&mut tc, o);
            tc
        };
        let (u, v, h) = (stamped(TurnOrigin::User), stamped(TurnOrigin::Voice), stamped(TurnOrigin::Heartbeat));
        let resumed = |calls: Vec<&ToolCall>| crate::components::chat::resumed_turn_origin(calls, "an-ordinary-chat");
        assert_eq!(resumed(vec![&u, &v]), TurnOrigin::Voice);
        assert_eq!(resumed(vec![&v, &h, &u]), TurnOrigin::Heartbeat);
        assert_eq!(resumed(vec![&u]), TurnOrigin::User);
        assert_eq!(resumed(vec![]), TurnOrigin::User);
        use crate::components::continuation_controller::strictest;
        assert_eq!(strictest([TurnOrigin::User, TurnOrigin::Voice]), Some(TurnOrigin::Voice));
        assert_eq!(strictest([TurnOrigin::Voice, TurnOrigin::User]), Some(TurnOrigin::Voice));
        assert_eq!(strictest([TurnOrigin::Voice, TurnOrigin::Heartbeat]), Some(TurnOrigin::Heartbeat));
    }
}
