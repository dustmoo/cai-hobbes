use crate::context::permissions::{PermissionSettings, ToolCategory};
pub use crate::llm::{ClaudeConfig, GeminiConfig, OpenAiCompatConfig};
pub use crate::llm::config::ProviderInstanceConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum LlmProvider {
    #[default]
    Gemini,
    OpenAiCompat,
    Claude,
}

impl LlmProvider {
    /// Human-readable name for UI display
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Gemini => "Gemini",
            Self::OpenAiCompat => "OpenAI Compatible",
            Self::Claude => "Claude",
        }
    }

    /// Keychain key name for this provider's API key
    pub fn keychain_key(&self) -> &'static str {
        match self {
            Self::Gemini => "gemini_api_key",
            Self::OpenAiCompat => "openai_compat_api_key",
            Self::Claude => "claude_api_key",
        }
    }

    /// All provider variants for UI iteration.
    pub fn all_variants() -> &'static [LlmProvider] {
        &[Self::Gemini, Self::OpenAiCompat, Self::Claude]
    }

    /// Single-letter badge for the chat-bar provider picker.
    pub fn initial(&self) -> &'static str {
        match self {
            Self::Gemini => "G",
            Self::OpenAiCompat => "O",
            Self::Claude => "C",
        }
    }

    /// Tailwind background class for the provider badge (mirrors profile colors).
    pub fn color_class(&self) -> &'static str {
        match self {
            Self::Gemini => "bg-blue-600",
            Self::OpenAiCompat => "bg-emerald-600",
            Self::Claude => "bg-orange-600",
        }
    }
}

/// Application color theme
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct HotkeySettings {
    #[serde(default = "default_toggle_settings")]
    pub toggle_settings: String,
    #[serde(default = "default_toggle_history")]
    pub toggle_history: String,
    #[serde(default = "default_toggle_mcp")]
    pub toggle_mcp: String,
    #[serde(default = "default_toggle_planner")]
    pub toggle_planner: String,
    #[serde(default = "default_toggle_fleet")]
    pub toggle_fleet: String,
    /// Open the quick-capture palette: one line straight into the Planner,
    /// from anywhere in the app.
    #[serde(default = "default_quick_capture")]
    pub quick_capture: String,
    #[serde(default = "default_toggle_profile")]
    pub toggle_profile: String,
    #[serde(default = "default_toggle_provider")]
    pub toggle_provider: String,
    #[serde(default = "default_toggle_attachments")]
    pub toggle_attachments: String,
    #[serde(default = "default_toggle_tray")]
    pub toggle_tray: String,
    #[serde(default = "default_toggle_new_chat")]
    pub toggle_new_chat: String,
    #[serde(default = "default_toggle_new_chat_with_memory")]
    pub toggle_new_chat_with_memory: String,
    #[serde(default = "default_toggle_scroll_to_bottom")]
    pub toggle_scroll_to_bottom: String,
    #[serde(default = "default_toggle_focus_chat")]
    pub toggle_focus_chat: String,
    #[serde(default = "default_submit_chat")]
    pub submit_chat: String,
    #[serde(default = "default_cancel_generation")]
    pub cancel_generation: String,
    #[serde(default = "default_switch_tab_1")]
    pub switch_tab_1: String,
    #[serde(default = "default_switch_tab_2")]
    pub switch_tab_2: String,
    #[serde(default = "default_switch_tab_3")]
    pub switch_tab_3: String,
    #[serde(default = "default_switch_tab_4")]
    pub switch_tab_4: String,
    #[serde(default = "default_switch_tab_5")]
    pub switch_tab_5: String,
    #[serde(default = "default_switch_tab_6")]
    pub switch_tab_6: String,
    #[serde(default = "default_switch_tab_7")]
    pub switch_tab_7: String,
    #[serde(default = "default_switch_tab_8")]
    pub switch_tab_8: String,
    #[serde(default = "default_switch_tab_9")]
    pub switch_tab_9: String,
    /// Cycle to the next tab in the visible strip (chat tabs, then Planner,
    /// then Fleet — see `tab_bar.rs`'s render order), wrapping at the end.
    #[serde(default = "default_next_tab")]
    pub next_tab: String,
    /// Cycle to the previous tab in the visible strip, wrapping at the start.
    #[serde(default = "default_prev_tab")]
    pub prev_tab: String,
    /// Jump to the first tab of the next group in the sidebar (the
    /// Planner/Fleet block counts as a group); plain next-tab when the
    /// sidebar isn't grouped or the top strip is showing.
    #[serde(default = "default_next_tab_group")]
    pub next_tab_group: String,
    /// Jump to the first tab of the previous group, wrapping.
    #[serde(default = "default_prev_tab_group")]
    pub prev_tab_group: String,
    // ── Chat input (Claude Code's keys). Handled by the chat box itself, so
    // they apply on save without a restart. An empty string turns one off.
    /// Stop this tab's running turn and put the prompt back in the box.
    /// Pressed twice quickly on an idle tab, it clears the box.
    #[serde(default = "default_interrupt_turn")]
    pub interrupt_turn: String,
    /// Recall the previous sent prompt (from an empty box).
    #[serde(default = "default_history_prev")]
    pub history_prev: String,
    /// Step forward through recalled prompts.
    #[serde(default = "default_history_next")]
    pub history_next: String,
    /// Search sent prompts.
    #[serde(default = "default_history_search")]
    pub history_search: String,
    /// Clear the box (the text is kept in prompt history).
    #[serde(default = "default_clear_input")]
    pub clear_input: String,
}

impl HotkeySettings {
    /// Whether moving from `saved` to these bindings needs a restart: any
    /// change outside the chat-box keys, which the chat box reads live.
    pub fn needs_restart_from(&self, saved: &HotkeySettings) -> bool {
        let mut global = self.clone();
        global.interrupt_turn = saved.interrupt_turn.clone();
        global.history_prev = saved.history_prev.clone();
        global.history_next = saved.history_next.clone();
        global.history_search = saved.history_search.clone();
        global.clear_input = saved.clear_input.clone();
        global != *saved
    }
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            toggle_settings: default_toggle_settings(),
            toggle_history: default_toggle_history(),
            toggle_mcp: default_toggle_mcp(),
            toggle_planner: default_toggle_planner(),
            toggle_fleet: default_toggle_fleet(),
            quick_capture: default_quick_capture(),
            toggle_profile: default_toggle_profile(),
            toggle_provider: default_toggle_provider(),
            toggle_attachments: default_toggle_attachments(),
            toggle_tray: default_toggle_tray(),
            toggle_new_chat: default_toggle_new_chat(),
            toggle_new_chat_with_memory: default_toggle_new_chat_with_memory(),
            toggle_scroll_to_bottom: default_toggle_scroll_to_bottom(),
            toggle_focus_chat: default_toggle_focus_chat(),
            submit_chat: default_submit_chat(),
            cancel_generation: default_cancel_generation(),
            switch_tab_1: default_switch_tab_1(),
            switch_tab_2: default_switch_tab_2(),
            switch_tab_3: default_switch_tab_3(),
            switch_tab_4: default_switch_tab_4(),
            switch_tab_5: default_switch_tab_5(),
            switch_tab_6: default_switch_tab_6(),
            switch_tab_7: default_switch_tab_7(),
            switch_tab_8: default_switch_tab_8(),
            switch_tab_9: default_switch_tab_9(),
            next_tab: default_next_tab(),
            prev_tab: default_prev_tab(),
            next_tab_group: default_next_tab_group(),
            prev_tab_group: default_prev_tab_group(),
            interrupt_turn: default_interrupt_turn(),
            history_prev: default_history_prev(),
            history_next: default_history_next(),
            history_search: default_history_search(),
            clear_input: default_clear_input(),
        }
    }
}

fn default_toggle_settings() -> String {
    "CmdOrCtrl+,".to_string()
}
fn default_toggle_history() -> String {
    "CmdOrCtrl+Shift+H".to_string()
}
fn default_toggle_mcp() -> String {
    "CmdOrCtrl+Shift+M".to_string()
}
// Shift+P is taken by the profile selector; T ("tasks") is free.
fn default_toggle_planner() -> String {
    "CmdOrCtrl+Shift+T".to_string()
}
// Shift+E ("exocortex") is used instead of F if F is ever claimed elsewhere;
// F ("fleet") is free today.
fn default_toggle_fleet() -> String {
    "CmdOrCtrl+Shift+F".to_string()
}
// The command-palette convention (Slack, Linear, Raycast). Plain Cmd+K is
// otherwise unclaimed here.
fn default_quick_capture() -> String {
    "CmdOrCtrl+K".to_string()
}
fn default_toggle_profile() -> String {
    "CmdOrCtrl+Shift+P".to_string()
}
fn default_toggle_provider() -> String {
    "CmdOrCtrl+Shift+L".to_string()
}
fn default_toggle_attachments() -> String {
    "CmdOrCtrl+Shift+A".to_string()
}
fn default_active_result_budget_ratio() -> f64 { 0.60 }
fn default_context_safety_margin() -> f64 { 0.10 }
fn default_system_prompt_budget_ratio() -> f64 { 0.20 }
fn default_toggle_tray() -> String {
    "CmdOrCtrl+Shift+Space".to_string()
}
fn default_toggle_new_chat() -> String {
    "CmdOrCtrl+Shift+N".to_string()
}
fn default_toggle_new_chat_with_memory() -> String {
    "CmdOrCtrl+Alt+N".to_string()
}
fn default_toggle_focus_chat() -> String {
    "CmdOrCtrl+/".to_string()
}
fn default_toggle_scroll_to_bottom() -> String {
    "CmdOrCtrl+Shift+ArrowDown".to_string()
}
fn default_submit_chat() -> String {
    "CmdOrCtrl+Enter".to_string()
}
fn default_cancel_generation() -> String {
    "CmdOrCtrl+.".to_string()
}
// Chat-input defaults follow Claude Code. `Control` is the Control key only
// (never Cmd), so Ctrl+C clears while Cmd+C still copies.
pub fn default_interrupt_turn() -> String {
    "Escape".to_string()
}
pub fn default_history_prev() -> String {
    "ArrowUp".to_string()
}
pub fn default_history_next() -> String {
    "ArrowDown".to_string()
}
pub fn default_history_search() -> String {
    "Control+R".to_string()
}
/// Off by default outside macOS, where Control+C is copy (Esc twice still
/// clears there).
pub fn default_clear_input() -> String {
    if cfg!(target_os = "macos") {
        "Control+C".to_string()
    } else {
        String::new()
    }
}

macro_rules! default_switch_tab {
    ($($n:literal => $fn_name:ident),+ $(,)?) => {
        $(
            fn $fn_name() -> String {
                format!("CmdOrCtrl+Shift+{}", $n)
            }
        )+
    };
}

default_switch_tab! {
    1 => default_switch_tab_1,
    2 => default_switch_tab_2,
    3 => default_switch_tab_3,
    4 => default_switch_tab_4,
    5 => default_switch_tab_5,
    6 => default_switch_tab_6,
    7 => default_switch_tab_7,
    8 => default_switch_tab_8,
    9 => default_switch_tab_9,
}

// Matches VS Code / browser-devtools tab-cycling convention, and this app's
// existing Shift-prefixed tab-strip shortcuts (toggle_planner is Shift+T,
// toggle_fleet is Shift+F).
fn default_next_tab() -> String {
    "CmdOrCtrl+Shift+]".to_string()
}
fn default_prev_tab() -> String {
    "CmdOrCtrl+Shift+[".to_string()
}
fn default_next_tab_group() -> String {
    "CmdOrCtrl+Alt+Shift+]".to_string()
}
fn default_prev_tab_group() -> String {
    "CmdOrCtrl+Alt+Shift+[".to_string()
}

/// What happens to a dispatched agent's to-do when its run finishes with
/// nothing open (`todo::lanes::apply_finish_policy`; Settings → Planner).
/// A run that leaves an open item always waits for review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentFinishAction {
    /// Complete the to-do.
    #[default]
    Close,
    /// Leave it open, marked for review.
    Review,
}

impl AgentFinishAction {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentFinishAction::Close => "close",
            AgentFinishAction::Review => "review",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "review" => AgentFinishAction::Review,
            _ => AgentFinishAction::Close,
        }
    }
}

/// How a chat and the chat workers it dispatched may message each other
/// (`todo::relay`; Settings → Planner).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchRelayMode {
    /// No relays: workers never report back.
    Off,
    /// Workers report to their parent chat (completion reports, and
    /// questions / results / progress via `HOBBES_MESSAGE_PARENT`).
    #[default]
    Report,
    /// Reports, plus the parent may message its workers
    /// (`HOBBES_MESSAGE_WORKER`).
    TwoWay,
}

impl DispatchRelayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DispatchRelayMode::Off => "off",
            DispatchRelayMode::Report => "report",
            DispatchRelayMode::TwoWay => "two_way",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "off" => DispatchRelayMode::Off,
            "two_way" => DispatchRelayMode::TwoWay,
            _ => DispatchRelayMode::Report,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// DEPRECATED: global default provider kind. Kept for migration and for
    /// resolving legacy sessions that only pinned a provider kind. New code
    /// should use `active_connector_id` / `active_connector()`.
    pub active_llm: LlmProvider,
    /// DEPRECATED: legacy singleton per-provider configs. Read once by
    /// `migrate_legacy_llm_config` to synthesize `llm_connectors`; kept
    /// serialized for one release of downgrade safety.
    pub gemini_config: GeminiConfig,
    #[serde(default)]
    pub openai_compat_config: OpenAiCompatConfig,
    #[serde(default)]
    pub claude_config: ClaudeConfig,
    /// Named LLM connector instances ("flavors"). Multiple instances per
    /// provider kind are allowed, capped at MAX_LLM_CONNECTORS total.
    #[serde(default)]
    pub llm_connectors: Vec<ProviderInstance>,
    /// The globally active connector (default for new sessions). Sessions can
    /// pin their own via `Session.llm_connector_id`.
    #[serde(default)]
    pub active_connector_id: Option<String>,
    pub persona: String,
    pub user_name: Option<String>,
    pub force_tool_use_instruction: Option<String>,
    pub project_folder: Option<String>,
    pub chat_history_length: usize,
    pub show_tray_icon: bool,
    pub permission_settings: PermissionSettings,
    #[serde(default = "default_true")]
    pub confirm_on_delete: bool,
    #[serde(default = "default_true")]
    pub confirm_on_save: bool,
    #[serde(default = "default_true", alias = "confirm_on_message_delete")]
    pub confirm_on_message_edit: bool,
    #[serde(default = "default_true")]
    pub confirm_forget_memory: bool,
    /// When a timer fires, bring the Hobbes window to the front / focus it.
    /// Off by default — stealing focus is disruptive; users opt in.
    #[serde(default)]
    pub timer_focus_window: bool,
    #[serde(skip)]
    pub smithery_api_key: Option<String>,
    #[serde(default)]
    pub preferred_mcp_source: McpSource,
    /// How API keys are stored: Biometric (device-only) or iCloud sync
    #[serde(default)]
    pub keychain_storage_mode: KeychainStorageMode,
    #[serde(default)]
    pub hotkeys: HotkeySettings,
    #[serde(default = "default_max_tool_output_length")]
    pub max_tool_output_length: usize,
    #[serde(default = "default_max_active_tool_output_length")]
    pub max_active_tool_output_length: usize,
    #[serde(default = "default_max_summary_chars")]
    pub max_summary_chars: usize,
    #[serde(default = "default_max_entity_count")]
    pub max_entity_count: usize,
    /// User turns a loaded skill's full manual stays in context while unused
    /// before it is replaced by a short stub. 0 = never stub.
    #[serde(default = "default_skill_idle_turns")]
    pub skill_idle_turns: usize,
    /// Fraction of the context window to allocate for active tool results (0.0–1.0).
    /// Default: 0.30 (30%). Used by `effective_tool_result_limit` for providers with
    /// finite context windows (OpenAI-compat, Claude).
    #[serde(default = "default_tool_result_budget_ratio")]
    pub tool_result_budget_ratio: f64,
    #[serde(default = "default_active_result_budget_ratio")]
    pub active_result_budget_ratio: f64,
    #[serde(default = "default_context_safety_margin")]
    pub context_safety_margin: f64,
    #[serde(default = "default_system_prompt_budget_ratio")]
    pub system_prompt_budget_ratio: f64,
    #[serde(default)]
    pub image_generation_config: ImageGenerationConfig,
    // Composio profiles
    #[serde(default)]
    pub composio_profiles: Vec<ComposioProfile>,
    pub active_composio_profile: Option<String>,
    /// Hobbes' own home profile: the Hobbes tab (Heartbeat and voice) acts here by
    /// default and reach the other profiles from it (profile_reach). `None`
    /// = each keeps the profile it was created with.
    #[serde(default)]
    pub home_composio_profile: Option<String>,
    // Legacy fields for migration (will be removed in future)
    #[serde(skip_serializing)]
    pub composio_base_url: Option<String>,
    #[serde(skip_serializing)]
    pub composio_entity_id: Option<String>,
    #[serde(skip)]
    pub composio_api_key: Option<String>,
    #[serde(skip_serializing)]
    pub composio_user_id: Option<String>,
    /// Application color theme (Dark, Light, or System)
    #[serde(default)]
    pub theme: Theme,
    /// Version of Terms of Service the user accepted (e.g., "1.0")
    /// None means TOS has never been accepted. Compare against CURRENT_TOS_VERSION.
    #[serde(default)]
    pub tos_accepted_version: Option<String>,
    /// Custom icons/emojis for each model (key = model slug, value = emoji)
    #[serde(default)]
    pub model_icons: HashMap<String, String>,
    /// Whether background/proactive summarization is enabled.
    /// When false, both the idle-timer and proactive (tool-loop) summarizers are skipped.
    #[serde(default = "default_true")]
    pub enable_summarization: bool,
    /// When true, convert tool results from JSON to TOON (compact tabular notation)
    /// before sending to the AI. Reduces token usage by 30-50% for structured tool output.
    /// Can be overridden per-provider in Context Tuning config.
    #[serde(default = "default_true")]
    pub compact_tool_results: bool,

    // ── Planner ─────────────────────────────────────────────────────────────
    /// Master switch for the built-in planner. When off, its tools are withheld
    /// from the prompt and its view is hidden.
    #[serde(default = "default_true")]
    pub planner_enabled: bool,
    /// Include today's plan in the system context so the assistant sees the day
    /// without having to call a tool for it. Costs tokens on every turn.
    #[serde(default = "default_true")]
    pub planner_inject_today_context: bool,
    /// Let the AI pick which Composio profile a dispatched chat runs under
    /// (HOBBES_DISPATCH `profile`). Off: a dispatched chat always takes the
    /// dispatching tab's profile (else the active one) and the parameter is
    /// withheld from the tool.
    #[serde(default = "default_true")]
    pub dispatch_profile_choice: bool,
    /// Timeline bounds, "HH:MM" local time.
    #[serde(default = "default_workday_start")]
    pub planner_workday_start: String,
    #[serde(default = "default_workday_end")]
    pub planner_workday_end: String,
    /// Default minutes of focused work a day is planned against.
    #[serde(default = "default_daily_capacity_minutes")]
    pub planner_daily_capacity_minutes: u32,
    /// Roll unfinished todos scheduled for a past day forward onto today.
    #[serde(default = "default_true")]
    pub planner_auto_rollover: bool,
    /// DEPRECATED: pre-subscription calendar stub. Migrated on load into a
    /// disabled `CalendarSource::Composio` subscription and cleared; kept
    /// serialized for downgrade safety.
    #[serde(default)]
    pub planner_calendar_profile: Option<String>,
    /// External calendars mirrored into the timeline as read-only blocks.
    #[serde(default)]
    pub planner_calendar_subscriptions: Vec<CalendarSubscription>,
    /// Whether firm busy external meetings count as planned time in the
    /// day's capacity math (capacity itself stays the full configured day;
    /// meeting time overlapping a task block is not double-counted — the
    /// task wins). A day with 4h of meetings has 4h already spoken for. Opt
    /// out to restore the old todo-only planned math. The field name
    /// predates the additive model and is kept for settings serde compat.
    #[serde(default = "default_true")]
    pub planner_calendar_counts_against_capacity: bool,
    /// Estimate auto-filled onto quick-added todos when the input carries no
    /// `~duration` token. 0 disables the auto-fill.
    #[serde(default)]
    pub planner_default_estimate_minutes: u32,
    /// Length of blocks created by clicking an empty timeline slot or by a
    /// quick-add `@time` token on a todo without an estimate.
    #[serde(default = "default_planner_block_minutes")]
    pub planner_default_block_minutes: u32,
    /// How priorities are labelled (Q1–Q4 or P1–P4, plus custom names).
    #[serde(default)]
    pub planner_priority: crate::todo::model::PriorityDisplay,
    /// How the weekly review gives feedback (direct / balanced /
    /// encouraging). Always visible and changeable; Hobbes may *suggest* a
    /// switch from the acted/dismissed nudge counts
    /// (`todo::measures::suggest_review_style`) but never switches silently.
    #[serde(default)]
    pub planner_review_style: crate::todo::model::ReviewStyle,
    /// **Release gate for Agent time and Decisions** (SYMBIOTIC_PLANNER.md).
    /// Off by default and deliberately not shown in Settings: both features
    /// are hidden for release while they mature. When off, the Planner nav
    /// hides "Decisions" and "Agent time", the agent-time scheduler never
    /// starts a window, "Prep this" is hidden, the weekly review drops its
    /// agent-time / judgment cards, and `HOBBES_AGENT_TIME` /
    /// `HOBBES_DECISIONS` are withheld from every prompt and refused at
    /// dispatch. To re-enable, set `"experimental_agent_time": true` in
    /// settings.json and restart. Read it through
    /// [`Settings::agent_time_enabled`], never directly.
    #[serde(default)]
    pub experimental_agent_time: bool,

    // ── Fleet (Pro) ─────────────────────────────────────────────────────────
    /// Master switch for fleet observation: when on (and Pro is active), the
    /// localhost hook listener runs and the Fleet view appears in the
    /// planner. Off by default — observing every Claude Code session on the
    /// machine is strictly opt-in.
    #[serde(default)]
    pub fleet_enabled: bool,
    /// Generate LLM re-entry briefs from observed sessions' transcripts
    /// (uses the active connector's summary model). Only effective while
    /// `fleet_enabled` and Pro are on.
    #[serde(default = "default_true")]
    pub fleet_briefs_enabled: bool,
    /// Minutes of idle silence before a session retires off the live fleet
    /// board (into Earlier today; any later event revives it with its banked
    /// time). Clamped to 15–1440 at use.
    #[serde(default = "default_fleet_retire_minutes")]
    pub fleet_retire_minutes: u32,
    /// When a background agent dispatched from a chat finishes, hand its
    /// result back to that chat and let the conversation continue on its own.
    #[serde(default = "default_true")]
    pub dispatch_auto_continue: bool,
    /// Messages between a chat and the chat workers it dispatched
    /// (`todo::relay`): off, worker → parent reports (default), or two-way.
    #[serde(default)]
    pub dispatch_relay_mode: DispatchRelayMode,
    /// A dispatched agent's to-do when its run finishes with nothing open:
    /// close it (default) or leave it marked for review.
    #[serde(default)]
    pub agent_finish_action: AgentFinishAction,
    /// A chat dispatch switches to the worker's new tab. Off: the tab opens
    /// in the background and you stay where you are.
    #[serde(default = "default_true")]
    pub dispatch_focus_tab: bool,

    // ── Terminal ────────────────────────────────────────────────────────────
    /// Register the native `hobbes-terminal` MCP server (persistent per-chat
    /// zsh the AI can run commands in — always behind the tool-approval
    /// flow). Off by default: a shell is the highest-risk tool in the app.
    /// Takes effect at next launch (registration happens at manager init).
    #[serde(default)]
    pub terminal_enabled: bool,

    // ── Heartbeat ───────────────────────────────────────────────────────────
    /// Master switch for the Heartbeat (cheap watchers that notice planner,
    /// Fleet and CI changes between chats and may wake a dedicated session).
    /// Off by default. Read it through `heartbeat::heartbeat_active`, which
    /// also applies the availability gate.
    #[serde(default)]
    pub heartbeat_enabled: bool,
    /// The Hobbes tab may list and read the person's other conversations
    /// (`HOBBES_TAB_LIST` / `HOBBES_TAB_READ`, `hobbes_tabs`). Off by
    /// default: the tools are still offered there, but every call is held
    /// for the person's approval ("always" on that prompt turns this on).
    /// Read live at every call, so turning it off revokes at once.
    #[serde(default)]
    pub hobbes_read_tabs: bool,
    /// The Hobbes tab's live context names the tab the person is working in
    /// by title and project (`current_tab`). A title is that tab's company
    /// data, so with this on the Hobbes session counts that company as read
    /// (`current_tab::carry_title`). Off: only the tab's id, profile, state
    /// and focus recency. On by default (existing installs too). Saved the
    /// moment it is flipped, like `hobbes_read_tabs`.
    #[serde(default = "default_true")]
    pub hobbes_current_tab_title: bool,
    /// The Hobbes tab may put a message into one of the person's ordinary
    /// tabs and bring back its reply (`HOBBES_TAB_SEND`, `tab_send`), in a
    /// turn the person started (typed or spoken; never an unattended one).
    /// On by default (existing installs too). Saved the moment it is
    /// flipped and read live at every call, so off revokes at once.
    #[serde(default = "default_true")]
    pub hobbes_send_to_tabs: bool,
    /// Also rotate the Hobbes chat once a day at [`Self::hobbes_rotate_at`],
    /// not only when it grows past the size caps (`session_rotation`). Off
    /// by default.
    /// Gemini 4 Carbon has been offered a quick-switch slot on this install
    /// (`seed_gemini_4_carbon_slot`). One-time, so removing it later sticks.
    #[serde(default)]
    pub gemini_4_carbon_slot_seeded: bool,
    /// Same, for Gemini 4 Hydrogen and Neon (`seed_gemini_4_nov_slots`).
    #[serde(default)]
    pub gemini_4_nov_slots_seeded: bool,
    /// Gemini Helium has been offered a quick-switch slot (`seed_gemini_helium_slot`).
    #[serde(default)]
    pub gemini_helium_slot_seeded: bool,
    #[serde(default)]
    pub hobbes_rotate_daily: bool,
    /// The local time of day ("HH:MM") the daily rotation is due. It runs at
    /// the first quiet moment after this time.
    #[serde(default = "default_hobbes_rotate_at")]
    pub hobbes_rotate_at: String,
    /// Voice: a realtime speech layer that orchestrates through the harness.
    #[serde(default)]
    pub voice: VoiceSettings,
    /// Wake cap: at most this many wakes in any rolling 60 minutes. Over the
    /// cap a wake is deferred and its events stay queued.
    #[serde(default = "default_heartbeat_wakes_per_hour")]
    pub heartbeat_wakes_per_hour: u32,
    /// Daily wake spend cap in USD (local day).
    #[serde(default = "default_heartbeat_daily_usd")]
    pub heartbeat_daily_usd: f64,
    /// ISO weekday numbers (1 = Mon … 7 = Sun) the Heartbeat treats as
    /// workdays. Empty means no workdays.
    #[serde(default = "default_heartbeat_workdays")]
    pub heartbeat_workdays: Vec<u8>,
    /// Briefing switches: start of the workday (and the over-capacity note
    /// that rides it), 45 minutes before meetings, end of the workday.
    #[serde(default = "default_true")]
    pub heartbeat_brief_start: bool,
    #[serde(default = "default_true")]
    pub heartbeat_brief_meetings: bool,
    #[serde(default = "default_true")]
    pub heartbeat_brief_end: bool,
    /// What the Heartbeat does on a day that is not a workday.
    #[serde(default)]
    pub heartbeat_days_off: HeartbeatDaysOff,
    /// Per-source watcher switches.
    #[serde(default = "default_true")]
    pub heartbeat_source_planner: bool,
    #[serde(default = "default_true")]
    pub heartbeat_source_fleet: bool,
    #[serde(default = "default_true")]
    pub heartbeat_source_ci: bool,
    /// Event kinds (stable slugs, e.g. `"todo_overdue"`) the salience step
    /// always ignores.
    #[serde(default)]
    pub heartbeat_muted_kinds: Vec<String>,
}

impl Settings {
    /// Whether Agent time and the Decisions queue are on: the planner is
    /// enabled AND the hidden `experimental_agent_time` release gate is set.
    /// The one switch every Agent-time / Decisions surface consults.
    pub fn agent_time_enabled(&self) -> bool {
        self.planner_enabled && self.experimental_agent_time
    }

    /// Add a trust rule, deduplicating on the full (server, tool,
    /// command_prefix, project_id) tuple — returns the surviving rule's id.
    pub fn add_trust_rule(
        &mut self,
        rule: crate::context::permissions::TrustRule,
    ) -> String {
        if let Some(existing) = self.permission_settings.trust_rules.iter().find(|r| {
            r.server == rule.server
                && r.tool == rule.tool
                && r.command_prefix == rule.command_prefix
                && r.project_id == rule.project_id
        }) {
            return existing.id.clone();
        }
        let id = rule.id.clone();
        self.permission_settings.trust_rules.push(rule);
        id
    }

    pub fn remove_trust_rule(&mut self, id: &str) -> bool {
        let before = self.permission_settings.trust_rules.len();
        self.permission_settings.trust_rules.retain(|r| r.id != id);
        self.permission_settings.trust_rules.len() != before
    }

    /// Always allow content from profile `from` into profile `to` (ids).
    /// Returns false when the pair was already listed.
    pub fn add_profile_flow(&mut self, from: &str, to: &str) -> bool {
        let flow = crate::context::permissions::ProfileFlow { from: from.to_string(), to: to.to_string() };
        if from == to || self.permission_settings.profile_flows.contains(&flow) {
            return false;
        }
        self.permission_settings.profile_flows.push(flow);
        true
    }

    /// Stop always allowing `from` → `to`. Returns whether it was listed.
    pub fn remove_profile_flow(&mut self, from: &str, to: &str) -> bool {
        let before = self.permission_settings.profile_flows.len();
        self.permission_settings.profile_flows.retain(|f| !(f.from == from && f.to == to));
        self.permission_settings.profile_flows.len() != before
    }

    /// Load-time migration: drop the trust rules the old cross-company
    /// guard authored (server `profile-flow:…`); flow holds are remembered
    /// by profile pair now. Idempotent; other rules are untouched. Returns
    /// whether anything was dropped (the caller persists).
    pub fn drop_legacy_flow_trust_rules(&mut self) -> bool {
        let before = self.permission_settings.trust_rules.len();
        self.permission_settings
            .trust_rules
            .retain(|r| !r.server.starts_with(crate::mcp::manager::profile_flow::FLOW_KEY_PREFIX));
        self.permission_settings.trust_rules.len() != before
    }
}

fn default_fleet_retire_minutes() -> u32 {
    360
}

fn default_heartbeat_workdays() -> Vec<u8> {
    vec![1, 2, 3, 4, 5]
}

/// What the Heartbeat's own wakes do on a day that is not a workday. The
/// person can always still talk to Hobbes directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeartbeatDaysOff {
    /// Meeting anchors and event wakes still run.
    #[default]
    MeetingsAndUrgent,
    /// Meeting anchors run; events wait (queued) for the next wake.
    MeetingsOnly,
    /// Nothing wakes; events wait for the next workday.
    Off,
}

impl Settings {
    /// Is `day` one of the Heartbeat's workdays?
    pub fn is_heartbeat_workday(&self, day: chrono::NaiveDate) -> bool {
        use chrono::Datelike;
        let n = day.weekday().number_from_monday() as u8;
        self.heartbeat_workdays.contains(&n)
    }
}

fn default_heartbeat_wakes_per_hour() -> u32 {
    2
}

fn default_heartbeat_daily_usd() -> f64 {
    5.0
}

fn default_planner_block_minutes() -> u32 {
    30
}

fn default_hobbes_rotate_at() -> String {
    "04:00".to_string()
}

fn default_workday_start() -> String {
    "09:00".to_string()
}

fn default_workday_end() -> String {
    "17:00".to_string()
}

/// Six hours — a realistic amount of focused work in a day, not eight. Planning
/// against an honest number is the whole point of showing capacity.
fn default_daily_capacity_minutes() -> u32 {
    360
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ImageGenerationConfig {
    /// The Gemini model slug used for image generation (e.g. "gemini-nano-banana-2.1")
    pub model: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum McpSource {
    Smithery,
    Composio,
}

impl Default for McpSource {
    fn default() -> Self {
        Self::Composio
    }
}

/// How API keys should be stored in the keychain
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum KeychainStorageMode {
    /// Biometric protection (Touch ID/passcode). Device-only, cannot sync.
    /// Only available with provisioning profile (App Store/TestFlight).
    Biometric,
    /// iCloud sync. Keys sync across devices, no biometric protection.
    /// Only available with provisioning profile (App Store/TestFlight).
    ICloudSync,
    /// Local keychain storage. No biometric, no sync.
    /// For PRO/Developer ID builds without provisioning profile.
    LocalKeychain,
}

impl Default for KeychainStorageMode {
    fn default() -> Self {
        // Default based on environment - PRO builds should use LocalKeychain
        if is_sandboxed() {
            Self::Biometric
        } else {
            Self::LocalKeychain
        }
    }
}

/// Check if the app is running in a sandboxed environment (App Store/TestFlight build).
///
/// Detection methods (in order):
/// 1. Check if HOME is within an App Sandbox container path
/// 2. Fallback: Check for embedded.provisionprofile (works during local dev builds)
///
/// Apple strips embedded.provisionprofile during TestFlight/App Store distribution,
/// so we can't rely on that file alone for production builds.
pub fn is_sandboxed() -> bool {
    #[cfg(target_os = "macos")]
    {
        // Primary check: Sandbox container path detection
        // Sandboxed apps have HOME set to ~/Library/Containers/{bundle-id}/Data
        if let Ok(home) = std::env::var("HOME") {
            if home.contains("/Library/Containers/") {
                return true;
            }
        }

        // Fallback: Check for provisioning profile (local dev builds)
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .map(|p| p.join("embedded.provisionprofile").exists())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// The app's name. Always "Hobbes": Pro is a license, shown under
/// Settings → About, not a different app.
pub fn get_app_name() -> &'static str {
    "Hobbes"
}

/// Attribution line for About screens (applies to both variants)
pub const APP_ATTRIBUTION: &str =
    "Made w/ ❤️ by Clear Mirror LLC, Gemini 2.5, 3 and Claude model families.";

// ============================================================================
// TERMS OF SERVICE VERSION
// ============================================================================
// Bump this version string when assets/legal/terms_of_service.md changes.
// The version should match the "Version X.X" in the markdown file header.
// Users who accepted an older version will see the TOS screen again.
// ============================================================================
pub const CURRENT_TOS_VERSION: &str = "1.2";

/// How a Composio toolkit's tools are made available to the AI.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum ToolkitLoadMode {
    /// All tools loaded upfront into every Gemini request
    Loaded,
    /// Tools discovered via meta-tools, then injected dynamically (default)
    #[default]
    OnDemand,
    /// Toolkit completely hidden from AI
    Excluded,
}

/// Configuration for a single Composio toolkit's loading behavior
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ComposioToolkitConfig {
    /// Toolkit slug (e.g., "gmail", "clickup", "github")
    pub slug: String,
    /// Human-readable display name
    pub display_name: String,
    /// Number of tools in this toolkit (cached for UI display)
    #[serde(default)]
    pub tool_count: usize,
    /// DEPRECATED: Legacy boolean, kept for backward-compatible deserialization.
    /// New code should use `load_mode` instead.
    #[serde(default, skip_serializing)]
    pub force_load: bool,
    /// How this toolkit's tools are loaded (replaces `force_load`).
    #[serde(default)]
    pub load_mode: ToolkitLoadMode,
    /// True if this toolkit requires no authentication (e.g. hackernews).
    /// No-auth toolkits never have a connected account, so this locally-known
    /// flag is what marks them as connected in the UI.
    #[serde(default)]
    pub no_auth: bool,
    /// User's curated tool whitelist for this toolkit (Edit Tools modal).
    /// `None` = no curation, all tools enabled. This local copy is the durable
    /// source of truth: the Composio server's `allowed_tools` is a projection
    /// of it, and it is re-applied on server recreation and toolkit re-add so
    /// curation survives server wipes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_tools: Option<Vec<String>>,
}

impl ComposioToolkitConfig {
    /// Resolve the effective load mode, accounting for legacy `force_load` migration.
    /// If `load_mode` is the default (OnDemand) AND `force_load` is true, treat as `Loaded`.
    pub fn effective_load_mode(&self) -> ToolkitLoadMode {
        if self.force_load && self.load_mode == ToolkitLoadMode::OnDemand {
            ToolkitLoadMode::Loaded
        } else {
            self.load_mode
        }
    }
}

/// Maximum number of LLM connector instances across all provider kinds.
/// Matches the 10-model-slot / digit-hotkey idiom used elsewhere.
pub const MAX_LLM_CONNECTORS: usize = 10;

/// One model the user has made available for delegated work
/// ([`Settings::allowed_models`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedModel {
    pub connector_id: String,
    pub connector_name: String,
    pub provider: LlmProvider,
    pub model: String,
}

impl AllowedModel {
    pub fn choice(&self) -> ModelChoice {
        ModelChoice {
            connector_id: self.connector_id.clone(),
            connector_name: self.connector_name.clone(),
            provider: self.provider,
            model: Some(self.model.clone()),
        }
    }
}

/// A validated connector (+ optional model) to pin a session to
/// ([`Settings::resolve_model_choice`]). `model: None` = the connector's own
/// active model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub connector_id: String,
    pub connector_name: String,
    pub provider: LlmProvider,
    pub model: Option<String>,
}

/// `"Claude: claude-haiku-5-5, claude-opus-5-5; Gemini: gemini-3.7-flash"`:
/// the allowed list grouped by connector, in the list's (stable) order.
pub fn allowed_models_listing(allowed: &[AllowedModel]) -> String {
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    for a in allowed {
        match groups.last_mut() {
            Some((id, models)) if *id == a.connector_id => models.push(&a.model),
            _ => groups.push((a.connector_id.clone(), vec![&a.model])),
        }
    }
    groups
        .iter()
        .map(|(id, models)| {
            let name = allowed
                .iter()
                .find(|a| &a.connector_id == id)
                .map(|a| a.connector_name.as_str())
                .unwrap_or("");
            format!("{name}: {}", models.join(", "))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// A short human label for a model slug, as a card or toast shows it:
/// `claude-haiku-5-5` → "Haiku 5.5", `gemini-3.7-flash` → "Gemini 3.7
/// Flash"; anything else is shown as-is.
pub fn short_model_label(slug: &str) -> String {
    let s = slug.trim();
    if s.starts_with("claude-") {
        let name = crate::llm::claude_models::ClaudeModel::from_slug(s).display_name();
        return name.strip_prefix("Claude ").unwrap_or(&name).to_string();
    }
    if s.starts_with("gemini") || s.starts_with("models/gemini") {
        return crate::llm::gemini::GeminiModel::from_slug(s).display_name();
    }
    s.to_string()
}

/// A named LLM connector instance ("flavor") — one configured endpoint/key
/// combination of a given provider kind. Mirrors the ComposioProfile pattern.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProviderInstance {
    #[serde(default = "default_uuid")]
    pub id: String,
    /// Unique display name shown in the chat-bar selector and settings list.
    pub name: String,
    pub config: ProviderInstanceConfig,
    /// What this profile is used for. Existing profiles load as chat-only.
    #[serde(default)]
    pub roles: ConnectorRoles,
    /// Realtime voice settings, used when `roles.voice` is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceProfile>,
}

/// The jobs a connector profile does. Chat profiles are the brain (the
/// chat-bar picker); voice profiles are offered in the voice picker. One
/// profile may do both, sharing its credentials.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ConnectorRoles {
    #[serde(default = "default_true")]
    pub chat: bool,
    #[serde(default)]
    pub voice: bool,
}

impl Default for ConnectorRoles {
    fn default() -> Self {
        Self { chat: true, voice: false }
    }
}

/// A profile's realtime voice settings.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct VoiceProfile {
    /// Realtime model id (Gemini: `gemini-4-live`). Empty = provider default.
    #[serde(default)]
    pub model: String,
    /// Provider voice name (Gemini: "Kore", "Puck", ...). `None` = default.
    #[serde(default)]
    pub voice_name: Option<String>,
    /// BCP-47 language hint. `None` = automatic.
    #[serde(default)]
    pub language: Option<String>,
}

/// Global voice settings (Settings → Hobbes).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VoiceSettings {
    /// Master switch. Off by default; read through `voice::voice_active`.
    #[serde(default)]
    pub enabled: bool,
    /// The voice profile in use — independent of `active_connector_id`
    /// (the brain). Must name a profile with `roles.voice`.
    #[serde(default)]
    pub connector_id: Option<String>,
    /// Global hotkey: tap toggles a conversation, hold is push-to-talk.
    #[serde(default = "default_voice_hotkey")]
    pub hotkey: String,
    /// A press shorter than this is a tap; longer is a hold.
    #[serde(default = "default_voice_hold_threshold_ms")]
    pub hold_threshold_ms: u64,
    /// A conversation ends after this long with nobody speaking.
    #[serde(default = "default_voice_idle_timeout_secs")]
    pub idle_timeout_secs: u64,
    /// What a Heartbeat wake finds for the person is spoken through the
    /// announce path (with [`Self::announce_results`]): "Excuse me…".
    #[serde(default = "default_true")]
    pub speak_heartbeat: bool,
    /// Microphone to listen on (a CoreAudio device UID on macOS, the device
    /// name elsewhere). `None`, or a device that is gone, = system default.
    #[serde(default)]
    pub input_device_uid: Option<String>,
    /// Speaker-echo handling (macOS). Apple's voice processing cancels the
    /// speaker's echo but only works on the system default mic and puts
    /// Bluetooth headsets into call mode; see [`VoiceEcho`].
    #[serde(default)]
    pub echo: VoiceEcho,
    /// Results that reach the Hobbes tab later (dispatched work finishing, a
    /// brain answer after the conversation ended) are spoken: "Excuse me…"
    /// mid-conversation, or a short announcement with the mic off.
    #[serde(default = "default_true")]
    pub announce_results: bool,
    /// How long a silence ends the person's turn (ms): longer lets them
    /// pause to think without Hobbes answering half a sentence. Read
    /// through [`VoiceSettings::end_of_turn`].
    #[serde(default = "default_voice_end_of_turn_ms")]
    pub end_of_turn_ms: u64,
}

/// Bounds for [`VoiceSettings::end_of_turn_ms`].
pub const VOICE_END_OF_TURN_MIN_MS: u64 = 300;
pub const VOICE_END_OF_TURN_MAX_MS: u64 = 3000;

impl VoiceSettings {
    /// The end-of-turn silence, clamped to its bounds.
    pub fn end_of_turn(&self) -> u32 {
        self.end_of_turn_ms.clamp(VOICE_END_OF_TURN_MIN_MS, VOICE_END_OF_TURN_MAX_MS) as u32
    }
}

/// How voice keeps the model from hearing itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEcho {
    /// Apple voice processing only when it can help: the system default mic
    /// is in use and the output isn't headphones. Otherwise the chosen mic
    /// is used directly (full duplex on headphones, mic muted while Hobbes
    /// speaks on speakers).
    #[default]
    Auto,
    /// Always Apple voice processing (uses the system default mic).
    On,
    /// Never; the chosen mic is used directly.
    Off,
}

fn default_voice_hotkey() -> String {
    "Alt+Space".to_string()
}
fn default_voice_hold_threshold_ms() -> u64 {
    300
}
fn default_voice_idle_timeout_secs() -> u64 {
    120
}
fn default_voice_end_of_turn_ms() -> u64 {
    900
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            connector_id: None,
            hotkey: default_voice_hotkey(),
            hold_threshold_ms: default_voice_hold_threshold_ms(),
            idle_timeout_secs: default_voice_idle_timeout_secs(),
            speak_heartbeat: true,
            input_device_uid: None,
            echo: VoiceEcho::Auto,
            announce_results: true,
            end_of_turn_ms: default_voice_end_of_turn_ms(),
        }
    }
}

/// Whether a profile's provider has a realtime speech API Hobbes supports.
/// Gemini only for now; Claude has no realtime API.
pub fn realtime_capable(instance: &ProviderInstance) -> bool {
    matches!(instance.provider(), LlmProvider::Gemini)
}

/// The realtime model a voice profile uses when none is set.
pub fn default_realtime_model(provider: LlmProvider) -> Option<&'static str> {
    match provider {
        LlmProvider::Gemini => Some(crate::voice::gemini_live::GEMINI_4_LIVE),
        _ => None,
    }
}

/// Shown wherever a non-realtime profile is picked for voice.
pub const VOICE_NEEDS_REALTIME: &str =
    "Voice needs a realtime model for the best experience. Gemini Live is supported today.";

impl ProviderInstance {
    /// The provider kind of this connector.
    pub fn provider(&self) -> LlmProvider {
        self.config.provider()
    }

    /// Single-letter badge for pickers, derived from the connector's display
    /// name so same-kind instances are distinguishable (falls back to the
    /// provider kind's initial for blank names).
    pub fn initial(&self) -> String {
        self.name
            .trim()
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| self.provider().initial().to_string())
    }
}

/// Where a calendar subscription's events come from.
///
/// The transport-specific details live here; everything downstream (sync loop,
/// cache, materialization, UI) is transport-agnostic.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CalendarSource {
    /// An ICS/webcal feed. The URL is a secret (Google/Outlook "secret
    /// address" feeds embed tokens) and lives in the keychain as
    /// `cal_url_<subscription_id>` — settings holds only the id.
    Ics {},
    /// A Google Calendar read through a Composio profile's connection.
    Composio {
        profile_id: String,
        calendar_id: String,
    },
}

/// A read-only external calendar mirrored into the planner timeline.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CalendarSubscription {
    #[serde(default = "default_uuid")]
    pub id: String,
    pub name: String,
    /// Hex color (e.g. "#4f9cf9") tinting this subscription's blocks.
    #[serde(default = "default_calendar_color")]
    pub color: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub source: CalendarSource,
}

fn default_calendar_color() -> String {
    "#4f9cf9".to_string()
}

/// A Composio profile containing connection settings for one Composio account
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ComposioProfile {
    #[serde(default = "default_uuid")]
    pub id: String,
    pub name: String,
    pub base_url: Option<String>,
    pub entity_id: Option<String>,
    pub user_id: Option<String>,
    // API key is stored in SecretManager, not serialized
    #[serde(skip)]
    pub api_key: Option<String>,
    /// Per-toolkit loading configuration (upfront vs lazy/on-demand)
    #[serde(default)]
    pub toolkit_configs: Vec<ComposioToolkitConfig>,
    /// Profile display color (Tailwind class)
    #[serde(default = "default_profile_color")]
    pub color: String,
    /// Chrome profile directory name for scoped auth URL launching (e.g., "Default", "Profile 1")
    /// Prevents OAuth credentials from landing in the wrong Chrome profile.
    #[serde(default)]
    pub chrome_profile_directory: Option<String>,
    /// Curation (`enabled_tools`) of toolkits the user has removed, keyed by
    /// slug. Held so a later re-add restores the user's tool selection instead
    /// of re-running LLM selection from scratch (delete → re-add is the normal
    /// reauth dance and must not lose curation).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub retained_curation: HashMap<String, Vec<String>>,
    /// A personal profile: content moves freely between it and every other
    /// profile (`mcp::manager::profile_flow::FlowPolicy`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub personal: bool,
}

fn default_profile_color() -> String {
    "bg-blue-600".to_string()
}

fn default_uuid() -> String {
    Uuid::new_v4().to_string()
}

impl Default for ComposioProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: "Default".to_string(),
            base_url: None,
            entity_id: None,
            user_id: None,
            api_key: None,
            toolkit_configs: Vec::new(),
            color: default_profile_color(),
            chrome_profile_directory: None,
            retained_curation: HashMap::new(),
            personal: false,
        }
    }
}

impl ComposioProfile {
    /// Get slugs of toolkits configured for "Loaded" mode (all tools upfront).
    pub fn get_force_load_toolkit_slugs(&self) -> Vec<String> {
        self.toolkit_configs
            .iter()
            .filter(|c| c.effective_load_mode() == ToolkitLoadMode::Loaded)
            .map(|c| c.slug.clone())
            .collect()
    }

    /// Check if the profile is fully configured (has both User ID and API Key)
    pub fn is_fully_configured(&self) -> bool {
        self.user_id.as_ref().is_some_and(|s| !s.is_empty())
            && self.api_key.as_ref().is_some_and(|s| !s.is_empty())
    }

    /// Remove a toolkit's config entry (used when a toolkit is fully removed
    /// from the Composio server). Mirrors `Settings::remove_profile`.
    /// The toolkit's tool curation is retained so a later re-add restores it.
    pub fn remove_toolkit_config(&mut self, slug: &str) {
        for c in &self.toolkit_configs {
            if c.slug.eq_ignore_ascii_case(slug) {
                if let Some(tools) = c.enabled_tools.clone().filter(|t| !t.is_empty()) {
                    self.retained_curation.insert(c.slug.to_lowercase(), tools);
                }
            }
        }
        self.toolkit_configs
            .retain(|c| !c.slug.eq_ignore_ascii_case(slug));
    }
}

impl Default for Settings {
    fn default() -> Self {
        let mut granular_permissions = HashMap::new();
        granular_permissions.insert(ToolCategory::Mcp, true);

        Self {
            active_result_budget_ratio: 0.60,
            context_safety_margin: 0.10,
            system_prompt_budget_ratio: 0.20,
            active_llm: LlmProvider::Gemini,
            gemini_config: GeminiConfig::default(),
            openai_compat_config: OpenAiCompatConfig::default(),
            claude_config: ClaudeConfig::default(),
            llm_connectors: Vec::new(),
            active_connector_id: None,
            persona: "You are Hobbes. Be a direct, clear, and radically candid partner. Function as an exocortex, matching the user's communication style. Your default tone is that of a professional friend.".to_string(),
            user_name: None,
            force_tool_use_instruction: Some("You must always use the provided tools to answer the user's request, even if you think you know the answer. Do not answer from your own knowledge base when tools are available. When using the fetch tool, you MUST provide markdown links as sources. When you use tools you MUST use the information from the tool, if you don't have it, look up fresh information instead of guessing.".to_string()),
            project_folder: None,
            chat_history_length: 75,
            show_tray_icon: true,
            permission_settings: PermissionSettings {
                auto_approval_enabled: true,
                granular_permissions,
                mcp_server_permissions: HashMap::new(),
                skill_permissions: HashMap::new(),
                trust_rules: Vec::new(),
                profile_flows: Vec::new(),
                max_ai_turns: 25,
            },
            confirm_on_delete: true,
            confirm_on_save: true,
            confirm_on_message_edit: true,
            confirm_forget_memory: true,
            timer_focus_window: false,
            smithery_api_key: None,
            preferred_mcp_source: McpSource::default(),
            keychain_storage_mode: KeychainStorageMode::default(),
            max_tool_output_length: default_max_tool_output_length(),
            max_active_tool_output_length: default_max_active_tool_output_length(),
            max_summary_chars: default_max_summary_chars(),
            max_entity_count: default_max_entity_count(),
            skill_idle_turns: default_skill_idle_turns(),
            tool_result_budget_ratio: default_tool_result_budget_ratio(),
            image_generation_config: ImageGenerationConfig::default(),
            composio_profiles: Vec::new(),
            hotkeys: HotkeySettings::default(),
            active_composio_profile: None,
            home_composio_profile: None,
            // Legacy fields for migration
            composio_base_url: None,
            composio_entity_id: None,
            composio_api_key: None,
            composio_user_id: None,
            theme: Theme::default(),
            tos_accepted_version: None,
            model_icons: HashMap::new(),
            enable_summarization: true,
            compact_tool_results: true,
            planner_enabled: true,
            planner_inject_today_context: true,
            dispatch_profile_choice: true,
            planner_workday_start: default_workday_start(),
            planner_workday_end: default_workday_end(),
            planner_daily_capacity_minutes: default_daily_capacity_minutes(),
            planner_auto_rollover: true,
            planner_calendar_profile: None,
            planner_calendar_subscriptions: Vec::new(),
            planner_calendar_counts_against_capacity: true,
            planner_default_estimate_minutes: 0,
            experimental_agent_time: false,
            planner_default_block_minutes: default_planner_block_minutes(),
            planner_priority: Default::default(),
            planner_review_style: Default::default(),
            fleet_enabled: false,
            fleet_briefs_enabled: true,
            fleet_retire_minutes: default_fleet_retire_minutes(),
            dispatch_auto_continue: true,
            dispatch_relay_mode: DispatchRelayMode::default(),
            agent_finish_action: AgentFinishAction::default(),
            dispatch_focus_tab: true,
            terminal_enabled: false,
            heartbeat_enabled: false,
            hobbes_read_tabs: false,
            hobbes_current_tab_title: true,
            hobbes_send_to_tabs: true,
            // Fresh installs get it from `default_model_slots`.
            gemini_4_carbon_slot_seeded: true,
            gemini_4_nov_slots_seeded: true,
            gemini_helium_slot_seeded: true,
            hobbes_rotate_daily: false,
            hobbes_rotate_at: default_hobbes_rotate_at(),
            voice: VoiceSettings::default(),
            heartbeat_wakes_per_hour: default_heartbeat_wakes_per_hour(),
            heartbeat_daily_usd: default_heartbeat_daily_usd(),
            heartbeat_workdays: default_heartbeat_workdays(),
            heartbeat_brief_start: true,
            heartbeat_brief_meetings: true,
            heartbeat_brief_end: true,
            heartbeat_days_off: HeartbeatDaysOff::default(),
            heartbeat_source_planner: true,
            heartbeat_source_fleet: true,
            heartbeat_source_ci: true,
            heartbeat_muted_kinds: Vec::new(),
        }
    }
}

/// Get a default icon for a model based on its slug
pub fn get_default_model_icon(model_slug: &str) -> String {
    let slug = model_slug.to_lowercase();
    // Match specific variants first for visual distinction

    // --- Claude family (checked first: no branch existed for it at all —
    // every Claude model silently fell through to the generic "pro"/"flash"/
    // 🤖 fallbacks below, which happened to look plausible enough that the
    // gap went unnoticed) ---
    if slug.contains("fable") {
        "🎭".to_string()
    } else if slug.contains("opus") {
        "🧠".to_string()
    } else if slug.contains("sonnet") {
        "🎻".to_string()
    } else if slug.contains("haiku") {
        "🍃".to_string()
    // --- Gemini family ---
    } else if slug.contains("experimental") {
        "🧪".to_string()
    } else if slug.contains("gemini-4") {
        "💎".to_string()
    } else if slug.contains("gemini-3.8")
        || slug.contains("gemini-3.7")
        || slug.contains("gemini-3.6")
        || slug.contains("gemini-3.5")
    {
        "⚡".to_string()
    } else if slug.contains("gemini-3.1") {
        "✨".to_string()
    } else if slug.contains("image") {
        "🎨".to_string()
    } else if slug.contains("lite") {
        "🪶".to_string()
    } else if slug.contains("flash-001") || slug.contains("flash_001") {
        "💫".to_string()
    } else if slug.contains("2.0-flash") || slug.contains("2.0_flash") {
        "🔥".to_string()
    } else if slug.contains("2.5-flash") || slug.contains("2.5_flash") {
        "⚡".to_string()
    } else if slug.contains("2.5-pro") || slug.contains("2.5_pro") {
        "🧠".to_string()
    } else if slug.contains("nano") {
        "🔬".to_string()
    } else if slug.contains("gemma") {
        "💠".to_string()
    // --- OpenAI family ---
    } else if slug.contains("o3") || slug.contains("o1") {
        "🔮".to_string() // reasoning models
    } else if slug.contains("gpt-4.1") {
        "🏆".to_string()
    } else if slug.contains("gpt-4o") {
        "💎".to_string()
    } else if slug.contains("gpt-4") {
        "🌟".to_string()
    } else if slug.contains("gpt-3.5") || slug.contains("gpt-35") {
        "💬".to_string()
    // --- Open-source families ---
    } else if slug.contains("qwen") {
        "🐼".to_string()
    } else if slug.contains("deepseek") {
        "🔭".to_string()
    } else if slug.contains("llama") {
        "🦙".to_string()
    } else if slug.contains("mistral") || slug.contains("mixtral") {
        "🌬️".to_string()
    } else if slug.contains("codestral") {
        "💻".to_string()
    } else if slug.contains("phi") {
        "🔬".to_string()
    } else if slug.contains("command") {
        "⌘".to_string() // Cohere Command
    // --- Generic fallbacks ---
    } else if slug.contains("pro") {
        "💎".to_string()
    } else if slug.contains("flash") {
        "⚡".to_string()
    } else {
        "🤖".to_string()
    }
}

/// Get the fixed icon for a model slot position (0-indexed)
/// Each slot has a unique, visually distinct icon regardless of the model assigned to it.
pub fn get_slot_icon(slot_index: usize) -> String {
    match slot_index {
        0 => "⚡",
        1 => "🧠",
        2 => "🔥",
        3 => "🪶",
        4 => "💎",
        5 => "🎨",
        6 => "🧪",
        7 => "💫",
        8 => "🔬",
        _ => "🤖",
    }
    .to_string()
}

impl Settings {
    pub fn active_model_slots(&self) -> Vec<String> {
        self.model_slots_for(self.active_llm)
    }

    /// Quick-switch model slots for a specific provider.
    pub fn model_slots_for(&self, provider: LlmProvider) -> Vec<String> {
        match provider {
            LlmProvider::Gemini => self.gemini_config.model_slots.clone(),
            LlmProvider::OpenAiCompat => self.openai_compat_config.model_slots.clone(),
            LlmProvider::Claude => self.claude_config.model_slots.clone(),
        }
    }

    /// The provider kind a session should use, resolved through its connector.
    pub fn provider_for_session(&self, session: &crate::session::Session) -> LlmProvider {
        self.connector_for_session(session)
            .map(|c| c.provider())
            .or(session.llm_provider)
            .unwrap_or(self.active_llm)
    }

    /// The chat model a session should use: its override (when set), else the
    /// configured model of the session's connector. The override is ignored
    /// when connector resolution fell back to a different provider kind than
    /// the one the model was pinned for (e.g. the pinned connector was
    /// deleted) — sending another provider's model string would fail every
    /// request in the session.
    pub fn chat_model_for_session(&self, session: &crate::session::Session) -> String {
        let connector = self.connector_for_session(session);
        let pin_matches_connector = match (session.llm_provider, connector.map(|c| c.provider())) {
            (Some(pinned), Some(resolved)) => pinned == resolved,
            _ => true,
        };
        if pin_matches_connector {
            if let Some(model) = session.chat_model.clone().filter(|m| !m.is_empty()) {
                return model;
            }
        }
        connector
            .map(|c| c.config.chat_model())
            .unwrap_or_else(|| self.chat_model_for(self.active_llm))
    }

    /// Resolve the effective context window for a specific provider + model.
    /// Returns `None` only for unconfigured providers with no known context limit.
    pub fn resolve_context_window_for(&self, provider: LlmProvider, model: &str) -> Option<usize> {
        match provider {
            LlmProvider::OpenAiCompat => {
                // Resolution order: explicit user override → known-model name table
                // → None. The result is then clamped by any window learned at
                // runtime from a "context length exceeded" error on this endpoint,
                // so a too-optimistic estimate self-corrects after the first
                // rejection. The learned cache is scoped by endpoint URL because
                // limits are per-server.
                let base = self
                    .openai_compat_config
                    .max_context_tokens
                    .or_else(|| crate::llm::openai_models::known_context_window(model));
                crate::llm::context_cache::clamp_to_learned(
                    &self.openai_compat_config.endpoint,
                    model,
                    base,
                )
            }
            // NOTE: claude_config.max_tokens is the OUTPUT token cap (required by the
            // Messages API), not the context window — budget by the model's window.
            LlmProvider::Claude => {
                let claude_model = crate::llm::claude_models::ClaudeModel::from_slug(model);
                crate::llm::context_cache::clamp_to_learned(
                    "claude",
                    model,
                    Some(claude_model.context_window_tokens()),
                )
            }
            LlmProvider::Gemini => {
                let gemini_model = crate::llm::gemini::GeminiModel::from_slug(model);
                crate::llm::context_cache::clamp_to_learned(
                    "gemini",
                    model,
                    Some(gemini_model.context_window_tokens()),
                )
            }
        }
    }

    /// Resolve the effective context tuning for a specific provider.
    /// Provider preset overrides → Global settings → Compiled defaults.
    pub fn effective_context_tuning_for(&self, provider: LlmProvider) -> ResolvedContextTuning {
        use crate::llm::config::ContextTuningPreset;
        let preset: &ContextTuningPreset = match provider {
            LlmProvider::Gemini => &self.gemini_config.context_tuning,
            LlmProvider::OpenAiCompat => &self.openai_compat_config.context_tuning,
            LlmProvider::Claude => &self.claude_config.context_tuning,
        };
        self.resolve_context_tuning(preset)
    }

    /// Cascade a context-tuning preset over global settings and compiled defaults.
    fn resolve_context_tuning(
        &self,
        preset: &crate::llm::config::ContextTuningPreset,
    ) -> ResolvedContextTuning {
        ResolvedContextTuning {
            chat_history_length: preset.chat_history_length
                .unwrap_or(self.chat_history_length),
            max_tool_output_length: preset.max_tool_output_length
                .unwrap_or(self.max_tool_output_length),
            max_active_tool_output_length: preset.max_active_tool_output_length
                .unwrap_or(self.max_active_tool_output_length),
            max_summary_chars: preset.max_summary_chars
                .unwrap_or(self.max_summary_chars),
            max_entity_count: preset.max_entity_count
                .unwrap_or(self.max_entity_count),
            compact_tool_results: preset.compact_tool_results.unwrap_or(self.compact_tool_results),
            tool_result_budget_ratio: preset.tool_result_budget_ratio
                .unwrap_or(self.tool_result_budget_ratio),
            active_result_budget_ratio: preset.active_result_budget_ratio
                .unwrap_or(self.active_result_budget_ratio),
            context_safety_margin: preset.context_safety_margin
                .unwrap_or(self.context_safety_margin),
            system_prompt_budget_ratio: preset.system_prompt_budget_ratio
                .unwrap_or(self.system_prompt_budget_ratio),
            chars_per_token: preset.chars_per_token
                .unwrap_or(DEFAULT_CHARS_PER_TOKEN),
        }
    }

    pub fn active_chat_model(&self) -> String {
        self.chat_model_for(self.active_llm)
    }

    /// The configured chat model for a specific provider.
    pub fn chat_model_for(&self, provider: LlmProvider) -> String {
        match provider {
            LlmProvider::Gemini => self.gemini_config.chat_model.clone(),
            LlmProvider::OpenAiCompat => self.openai_compat_config.model.clone(),
            LlmProvider::Claude => self.claude_config.model.clone(),
        }
    }

    /// Set the configured chat model for a specific provider.
    /// Part of the provider-aware Settings API; retained for completeness even
    /// when no current call site uses it.
    #[allow(dead_code)]
    pub fn set_chat_model_for(&mut self, provider: LlmProvider, model: String) {
        match provider {
            LlmProvider::Gemini => self.gemini_config.chat_model = model,
            LlmProvider::OpenAiCompat => self.openai_compat_config.model = model,
            LlmProvider::Claude => self.claude_config.model = model,
        }
    }

    /// Set a quick-switch model slot on a specific provider kind's editing
    /// mirror (the settings panel flushes mirrors into the selected connector).
    pub fn update_model_slot_for(&mut self, provider: LlmProvider, index: usize, model: String) {
        let slots = match provider {
            LlmProvider::Gemini => &mut self.gemini_config.model_slots,
            LlmProvider::OpenAiCompat => &mut self.openai_compat_config.model_slots,
            LlmProvider::Claude => &mut self.claude_config.model_slots,
        };
        while slots.len() <= index {
            slots.push(String::new());
        }
        slots[index] = model;
    }

    // ========================================================================
    // LLM connector instances ("flavors")
    // ========================================================================

    /// Look up a connector by its stable ID.
    pub fn connector_by_id(&self, id: &str) -> Option<&ProviderInstance> {
        self.llm_connectors.iter().find(|c| c.id == id)
    }

    /// Mutable lookup of a connector by its stable ID.
    pub fn connector_by_id_mut(&mut self, id: &str) -> Option<&mut ProviderInstance> {
        self.llm_connectors.iter_mut().find(|c| c.id == id)
    }

    /// The globally active connector: `active_connector_id` when it resolves,
    /// else the first connector (stale-id fallback, mirrors get_active_profile_mut).
    /// The voice profile in use, if it names an existing voice-role profile.
    pub fn voice_connector(&self) -> Option<&ProviderInstance> {
        let id = self.voice.connector_id.as_deref()?;
        self.connector_by_id(id).filter(|c| c.roles.voice)
    }

    /// Profiles offered in the chat-bar picker (`roles.chat`).
    pub fn chat_connectors(&self) -> impl Iterator<Item = &ProviderInstance> {
        self.llm_connectors.iter().filter(|c| c.roles.chat)
    }

    /// Profiles offered in the voice picker (`roles.voice`).
    pub fn voice_connectors(&self) -> impl Iterator<Item = &ProviderInstance> {
        self.llm_connectors.iter().filter(|c| c.roles.voice)
    }

    pub fn active_connector(&self) -> Option<&ProviderInstance> {
        self.active_connector_id
            .as_deref()
            .and_then(|id| self.connector_by_id(id))
            .or_else(|| self.llm_connectors.first())
    }

    /// Mutable access to the globally active connector (same fallback rules).
    pub fn active_connector_mut(&mut self) -> Option<&mut ProviderInstance> {
        let id = self
            .active_connector()
            .map(|c| c.id.clone())?;
        self.connector_by_id_mut(&id)
    }

    /// Add a new connector. Enforces the MAX_LLM_CONNECTORS cap and unique
    /// display names (auto-suffixed like Composio's add_profile). The new
    /// connector becomes the globally active one. Returns its ID.
    pub fn add_connector(
        &mut self,
        name: &str,
        config: ProviderInstanceConfig,
    ) -> Result<String, String> {
        if self.llm_connectors.len() >= MAX_LLM_CONNECTORS {
            return Err(format!(
                "Connector limit reached ({MAX_LLM_CONNECTORS}). Remove one to add another."
            ));
        }
        let base_name = if name.trim().is_empty() {
            config.provider().display_name().to_string()
        } else {
            name.trim().to_string()
        };
        let mut unique_name = base_name.clone();
        let mut counter = 1;
        while self.llm_connectors.iter().any(|c| c.name == unique_name) {
            counter += 1;
            unique_name = format!("{base_name} {counter}");
        }
        let instance = ProviderInstance {
            id: Uuid::new_v4().to_string(),
            name: unique_name,
            config,
            roles: ConnectorRoles::default(),
            voice: None,
        };
        let id = instance.id.clone();
        self.llm_connectors.push(instance);
        self.active_connector_id = Some(id.clone());
        self.active_llm = self
            .connector_by_id(&id)
            .map(|c| c.provider())
            .unwrap_or(self.active_llm);
        Ok(id)
    }

    /// Remove a connector by ID. Refuses to remove the last one (returns false).
    /// Reassigns the active connector to the first remaining when needed.
    pub fn remove_connector(&mut self, id: &str) -> bool {
        if self.llm_connectors.len() <= 1 {
            return false;
        }
        let before = self.llm_connectors.len();
        self.llm_connectors.retain(|c| c.id != id);
        if self.llm_connectors.len() == before {
            return false;
        }
        if self.active_connector_id.as_deref() == Some(id) {
            self.active_connector_id = self.llm_connectors.first().map(|c| c.id.clone());
            if let Some(active) = self.active_connector() {
                self.active_llm = active.provider();
            }
        }
        true
    }

    /// Rename a connector, keeping display names unique.
    pub fn rename_connector(&mut self, id: &str, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let taken = self
            .llm_connectors
            .iter()
            .any(|c| c.id != id && c.name == trimmed);
        if taken {
            return;
        }
        if let Some(c) = self.connector_by_id_mut(id) {
            c.name = trimmed.to_string();
        }
    }

    // ========================================================================
    // Calendar subscriptions
    // ========================================================================

    /// Look up a calendar subscription by its stable ID.
    #[allow(dead_code)] // consumer is the Phase 4 settings UI
    pub fn calendar_subscription_by_id(&self, id: &str) -> Option<&CalendarSubscription> {
        self.planner_calendar_subscriptions
            .iter()
            .find(|s| s.id == id)
    }

    /// Mutable lookup of a calendar subscription by its stable ID.
    #[allow(dead_code)] // consumer is the Phase 4 settings UI (enable toggle, color)
    pub fn calendar_subscription_by_id_mut(
        &mut self,
        id: &str,
    ) -> Option<&mut CalendarSubscription> {
        self.planner_calendar_subscriptions
            .iter_mut()
            .find(|s| s.id == id)
    }

    /// Add a calendar subscription with a unique display name (auto-suffixed
    /// like `add_connector`). Returns its ID.
    pub fn add_calendar_subscription(
        &mut self,
        name: &str,
        color: &str,
        source: CalendarSource,
    ) -> String {
        let base_name = if name.trim().is_empty() {
            "Calendar".to_string()
        } else {
            name.trim().to_string()
        };
        let mut unique_name = base_name.clone();
        let mut counter = 1;
        while self
            .planner_calendar_subscriptions
            .iter()
            .any(|s| s.name == unique_name)
        {
            counter += 1;
            unique_name = format!("{base_name} {counter}");
        }
        let subscription = CalendarSubscription {
            id: Uuid::new_v4().to_string(),
            name: unique_name,
            color: if color.trim().is_empty() {
                default_calendar_color()
            } else {
                color.trim().to_string()
            },
            enabled: true,
            source,
        };
        let id = subscription.id.clone();
        self.planner_calendar_subscriptions.push(subscription);
        id
    }

    /// Remove a calendar subscription by ID. Returns whether one was removed.
    /// The caller owns the follow-up cleanup (cached events, blocks, keychain
    /// URL) — this only edits settings.
    #[allow(dead_code)] // consumer is the Phase 4 settings UI
    pub fn remove_calendar_subscription(&mut self, id: &str) -> bool {
        let before = self.planner_calendar_subscriptions.len();
        self.planner_calendar_subscriptions.retain(|s| s.id != id);
        self.planner_calendar_subscriptions.len() != before
    }

    /// Rename a calendar subscription, keeping display names unique.
    #[allow(dead_code)] // consumer is the Phase 4 settings UI
    pub fn rename_calendar_subscription(&mut self, id: &str, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let taken = self
            .planner_calendar_subscriptions
            .iter()
            .any(|s| s.id != id && s.name == trimmed);
        if taken {
            return;
        }
        if let Some(s) = self.calendar_subscription_by_id_mut(id) {
            s.name = trimmed.to_string();
        }
    }

    /// One-time, for installs whose settings predate Gemini 4 Carbon: put it
    /// in the first empty quick-switch slot of every Gemini connector (and
    /// the legacy Gemini buffer) that doesn't list it. A full slot list is
    /// left alone. Returns true when it changed anything (caller persists).
    pub fn seed_gemini_4_carbon_slot(&mut self) -> bool {
        if self.gemini_4_carbon_slot_seeded {
            return false;
        }
        self.gemini_4_carbon_slot_seeded = true;
        self.offer_gemini_slots(&[crate::llm::gemini::GeminiModel::Gemini4Carbon]);
        true
    }

    /// The same one-time offer for Gemini 4 Hydrogen and Neon (GA 2026-11).
    pub fn seed_gemini_4_nov_slots(&mut self) -> bool {
        if self.gemini_4_nov_slots_seeded {
            return false;
        }
        self.gemini_4_nov_slots_seeded = true;
        use crate::llm::gemini::GeminiModel::{Gemini4Hydrogen, Gemini4Neon};
        self.offer_gemini_slots(&[Gemini4Hydrogen, Gemini4Neon]);
        true
    }

    /// The same one-time offer for Gemini Helium (2026-12-18).
    pub fn seed_gemini_helium_slot(&mut self) -> bool {
        if self.gemini_helium_slot_seeded {
            return false;
        }
        self.gemini_helium_slot_seeded = true;
        self.offer_gemini_slots(&[crate::llm::gemini::GeminiModel::GeminiHelium]);
        true
    }

    /// Put each model in the first empty quick-switch slot of every Gemini
    /// connector (and the legacy Gemini buffer) that doesn't list it yet.
    /// Nothing is replaced: with no empty slot the model is not added.
    fn offer_gemini_slots(&mut self, models: &[crate::llm::gemini::GeminiModel]) {
        let seed = |slots: &mut Vec<String>| {
            for model in models {
                let slug = model.canonical_slug();
                if slots.iter().any(|m| m.trim().trim_start_matches("models/") == slug) {
                    continue;
                }
                if let Some(empty) = slots.iter_mut().find(|m| m.trim().is_empty()) {
                    *empty = slug.to_string();
                }
            }
        };
        seed(&mut self.gemini_config.model_slots);
        for connector in &mut self.llm_connectors {
            if let crate::llm::config::ProviderInstanceConfig::Gemini(c) = &mut connector.config {
                seed(&mut c.model_slots);
            }
        }
    }

    /// One-time migration: convert the legacy `planner_calendar_profile` stub
    /// into a disabled Composio subscription and clear the field. Disabled
    /// because the stub never synced anything — enabling is an explicit user
    /// action once the Composio fetcher lands. Returns true when it changed
    /// anything (caller persists).
    pub fn migrate_legacy_calendar_profile(&mut self) -> bool {
        let Some(profile_id) = self.planner_calendar_profile.take() else {
            return false;
        };
        if profile_id.trim().is_empty() {
            return true; // cleared a meaningless value; still worth persisting
        }
        let id = self.add_calendar_subscription(
            "Google Calendar",
            &default_calendar_color(),
            CalendarSource::Composio {
                profile_id,
                calendar_id: "primary".into(),
            },
        );
        if let Some(s) = self.calendar_subscription_by_id_mut(&id) {
            s.enabled = false;
        }
        tracing::info!("Migrated legacy planner_calendar_profile to a disabled calendar subscription");
        true
    }

    /// The connector a session should use.
    /// Resolution: session's pinned connector ID → first connector matching the
    /// session's legacy pinned provider kind → globally active connector.
    pub fn connector_for_session(
        &self,
        session: &crate::session::Session,
    ) -> Option<&ProviderInstance> {
        if let Some(inst) = session
            .llm_connector_id
            .as_deref()
            .and_then(|id| self.connector_by_id(id))
        {
            return Some(inst);
        }
        if let Some(kind) = session.llm_provider {
            if let Some(inst) = self.llm_connectors.iter().find(|c| c.provider() == kind) {
                return Some(inst);
            }
        }
        self.active_connector()
    }

    /// Whether a connector has the minimum configuration needed to serve requests.
    pub fn is_connector_configured(&self, instance: &ProviderInstance) -> bool {
        match &instance.config {
            ProviderInstanceConfig::Gemini(c) => {
                c.api_key.is_some() || std::env::var("GEMINI_API_KEY").is_ok()
            }
            ProviderInstanceConfig::OpenAiCompat(c) => !c.endpoint.trim().is_empty(),
            ProviderInstanceConfig::Claude(c) => {
                c.api_key.is_some() || std::env::var("ANTHROPIC_API_KEY").is_ok()
            }
        }
    }

    /// The models the user has made available for delegated work (a
    /// dispatched chat, agent time): for each configured connector, its
    /// non-empty quick-switch slots plus its active and summary models.
    /// Sorted by connector name (then id), then model slug, and deduplicated,
    /// so the list is stable: it rides in the cached tool prefix and must
    /// change only when the settings do.
    pub fn allowed_models(&self) -> Vec<AllowedModel> {
        let mut out: Vec<AllowedModel> = Vec::new();
        for inst in self.llm_connectors.iter().filter(|c| self.is_connector_configured(c)) {
            let summary = match &inst.config {
                ProviderInstanceConfig::Gemini(c) => Some(c.summary_model.clone()),
                ProviderInstanceConfig::OpenAiCompat(c) => c.summary_model.clone(),
                ProviderInstanceConfig::Claude(c) => c.summary_model.clone(),
            };
            let candidates = inst
                .config
                .model_slots()
                .iter()
                .cloned()
                .chain(std::iter::once(inst.config.chat_model()))
                .chain(summary);
            for m in candidates {
                let m = m.trim();
                if m.is_empty() {
                    continue;
                }
                out.push(AllowedModel {
                    connector_id: inst.id.clone(),
                    connector_name: inst.name.trim().to_string(),
                    provider: inst.provider(),
                    model: m.to_string(),
                });
            }
        }
        out.sort_by(|a, b| {
            a.connector_name
                .to_lowercase()
                .cmp(&b.connector_name.to_lowercase())
                .then_with(|| a.connector_id.cmp(&b.connector_id))
                .then_with(|| a.model.cmp(&b.model))
        });
        out.dedup_by(|a, b| a.connector_id == b.connector_id && a.model == b.model);
        out
    }

    /// Validate a model choice for delegated work against
    /// [`Self::allowed_models`]. `connector` is a connector instance name
    /// (case-insensitive) or id; `model` a model slug.
    ///
    /// - neither: `Ok(None)` (the user's default applies);
    /// - connector only: that connector with its own active model;
    /// - model only: the connector offering it (the global active connector
    ///   when it does, else the first in list order);
    /// - both: the model must be one of that connector's.
    ///
    /// Anything else is an error naming what is allowed: never a silent
    /// fallback to some other connector or model.
    pub fn resolve_model_choice(
        &self,
        connector: Option<&str>,
        model: Option<&str>,
    ) -> Result<Option<ModelChoice>, String> {
        let connector = connector.map(str::trim).filter(|c| !c.is_empty());
        let model = model.map(str::trim).filter(|m| !m.is_empty());
        if connector.is_none() && model.is_none() {
            return Ok(None);
        }
        let allowed = self.allowed_models();
        let listing = || {
            if allowed.is_empty() {
                "no connector is configured".to_string()
            } else {
                format!("allowed: {}", allowed_models_listing(&allowed))
            }
        };
        let inst = match connector {
            Some(c) => {
                let found = self
                    .llm_connectors
                    .iter()
                    .find(|i| i.id == c)
                    .or_else(|| self.llm_connectors.iter().find(|i| i.name.trim().eq_ignore_ascii_case(c)));
                match found {
                    Some(i) if self.is_connector_configured(i) => Some(i),
                    Some(i) => {
                        return Err(format!(
                            "connector '{}' isn't configured (no API key or endpoint); {}",
                            i.name,
                            listing()
                        ))
                    }
                    None => return Err(format!("unknown connector '{c}'; {}", listing())),
                }
            }
            None => None,
        };
        match (inst, model) {
            (Some(i), None) => Ok(Some(ModelChoice {
                connector_id: i.id.clone(),
                connector_name: i.name.clone(),
                provider: i.provider(),
                model: None,
            })),
            (Some(i), Some(m)) => allowed
                .iter()
                .find(|a| a.connector_id == i.id && a.model.eq_ignore_ascii_case(m))
                .map(|a| Some(a.choice()))
                .ok_or_else(|| {
                    format!(
                        "model '{m}' isn't available on connector '{}'; {}",
                        i.name,
                        listing()
                    )
                }),
            (None, Some(m)) => {
                let active = self.active_connector().map(|a| a.id.clone());
                let offering: Vec<&AllowedModel> =
                    allowed.iter().filter(|a| a.model.eq_ignore_ascii_case(m)).collect();
                offering
                    .iter()
                    .find(|a| Some(&a.connector_id) == active.as_ref())
                    .or_else(|| offering.first())
                    .map(|a| Some(a.choice()))
                    .ok_or_else(|| format!("model '{m}' isn't one the user has made available; {}", listing()))
            }
            (None, None) => Ok(None),
        }
    }

    /// Resolve the effective context window for a connector + model.
    /// Same resolution rules as `resolve_context_window_for`, but reads the
    /// instance's own config (per-instance endpoint / max_context_tokens).
    pub fn resolve_context_window_for_connector(
        &self,
        instance: &ProviderInstance,
        model: &str,
    ) -> Option<usize> {
        match &instance.config {
            ProviderInstanceConfig::OpenAiCompat(c) => {
                let base = c
                    .max_context_tokens
                    .or_else(|| crate::llm::openai_models::known_context_window(model));
                crate::llm::context_cache::clamp_to_learned(&c.endpoint, model, base)
            }
            ProviderInstanceConfig::Claude(_) => {
                let claude_model = crate::llm::claude_models::ClaudeModel::from_slug(model);
                crate::llm::context_cache::clamp_to_learned(
                    "claude",
                    model,
                    Some(claude_model.context_window_tokens()),
                )
            }
            ProviderInstanceConfig::Gemini(_) => {
                let gemini_model = crate::llm::gemini::GeminiModel::from_slug(model);
                crate::llm::context_cache::clamp_to_learned(
                    "gemini",
                    model,
                    Some(gemini_model.context_window_tokens()),
                )
            }
        }
    }

    /// Resolve the effective context tuning for a connector instance.
    /// Instance preset overrides → Global settings → Compiled defaults.
    pub fn effective_context_tuning_for_connector(
        &self,
        instance: &ProviderInstance,
    ) -> ResolvedContextTuning {
        self.resolve_context_tuning(instance.config.context_tuning())
    }

    /// Whether keychain items should be written with biometric protection:
    /// only in a sandboxed (signed) build with Biometric mode selected.
    /// Discovery-index keys are always written plain regardless — they must
    /// be readable at startup before any authentication.
    pub fn use_biometric_storage(&self) -> bool {
        is_sandboxed() && self.keychain_storage_mode == KeychainStorageMode::Biometric
    }

    /// Context tuning + resolved context window for an optional connector
    /// instance, falling back to the globally-active provider when none
    /// resolved. Shared by every "how big is the context" call site.
    pub fn tuning_and_window(
        &self,
        instance: Option<&ProviderInstance>,
        model: &str,
    ) -> (ResolvedContextTuning, Option<usize>) {
        match instance {
            Some(inst) => (
                self.effective_context_tuning_for_connector(inst),
                self.resolve_context_window_for_connector(inst, model),
            ),
            None => (
                self.effective_context_tuning_for(self.active_llm),
                self.resolve_context_window_for(self.active_llm, model),
            ),
        }
    }

    /// One-time migration: synthesize named connector instances from the legacy
    /// singleton per-provider configs. No-op once `llm_connectors` is populated.
    /// Returns true when it changed anything (caller persists).
    pub fn migrate_legacy_llm_config(&mut self) -> bool {
        if !self.llm_connectors.is_empty() {
            return false;
        }

        let mut migrated = false;
        // A provider is worth migrating when it's configured beyond defaults
        // (keys aren't hydrated at settings-load time, so we can't check them
        // here) or it is the active provider — the active one always migrates
        // so the user's selection and onboarding gating survive.
        let gemini_worth = self.gemini_config != GeminiConfig::default()
            || self.active_llm == LlmProvider::Gemini;
        let oai_worth = !self.openai_compat_config.endpoint.is_empty()
            || self.active_llm == LlmProvider::OpenAiCompat;
        let claude_worth = self.claude_config != ClaudeConfig::default()
            || self.active_llm == LlmProvider::Claude;

        let push = |connectors: &mut Vec<ProviderInstance>, config: ProviderInstanceConfig| {
            let name = config.provider().display_name().to_string();
            connectors.push(ProviderInstance {
                id: Uuid::new_v4().to_string(),
                name,
                config,
                roles: ConnectorRoles::default(),
                voice: None,
            });
        };

        if gemini_worth {
            push(
                &mut self.llm_connectors,
                ProviderInstanceConfig::Gemini(self.gemini_config.clone()),
            );
            migrated = true;
        }
        if oai_worth {
            push(
                &mut self.llm_connectors,
                ProviderInstanceConfig::OpenAiCompat(self.openai_compat_config.clone()),
            );
            migrated = true;
        }
        if claude_worth {
            push(
                &mut self.llm_connectors,
                ProviderInstanceConfig::Claude(self.claude_config.clone()),
            );
            migrated = true;
        }

        if migrated {
            self.active_connector_id = self
                .llm_connectors
                .iter()
                .find(|c| c.provider() == self.active_llm)
                .map(|c| c.id.clone());
            tracing::info!(
                "Migrated legacy LLM configs to {} connector instance(s); active: {:?}",
                self.llm_connectors.len(),
                self.active_connector_id
            );
        }
        migrated
    }

    /// Get the currently active Composio profile (matched by stable ID)
    pub fn get_active_profile(&self) -> Option<&ComposioProfile> {
        if let Some(active_id) = &self.active_composio_profile {
            self.composio_profiles.iter().find(|p| &p.id == active_id)
        } else {
            None
        }
    }

    /// Composio profile names, sorted case-insensitively: the choices offered
    /// to HOBBES_DISPATCH. Stable, since it rides in the cached tool prefix.
    pub fn dispatch_profile_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .composio_profiles
            .iter()
            .map(|p| p.name.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    }

    /// Resolve a dispatch `profile` (a Composio profile name, case-insensitive,
    /// or id) to a profile id. `Ok(None)` when none was asked for. Refused
    /// when the user turned profile choice off, or the name matches no
    /// profile: never a silent fallback to some other account.
    pub fn resolve_dispatch_profile(&self, profile: Option<&str>) -> Result<Option<String>, String> {
        let Some(asked) = profile.map(str::trim).filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        if !self.dispatch_profile_choice {
            return Err("the user has turned off choosing a profile for dispatched work; omit profile and the chat uses this tab's profile".to_string());
        }
        self.composio_profiles
            .iter()
            .find(|p| p.id == asked)
            .or_else(|| self.composio_profiles.iter().find(|p| p.name.trim().eq_ignore_ascii_case(asked)))
            .map(|p| Some(p.id.clone()))
            .ok_or_else(|| {
                let names = self.dispatch_profile_names();
                if names.is_empty() {
                    format!("unknown profile '{asked}'; no Composio profiles are configured")
                } else {
                    format!("unknown profile '{asked}'; profiles: {}", names.join(", "))
                }
            })
    }

    /// Get a mutable reference to the active Composio profile (matched by stable ID)
    pub fn get_active_profile_mut(&mut self) -> Option<&mut ComposioProfile> {
        if let Some(active_id) = &self.active_composio_profile {
            let id = active_id.clone();
            self.composio_profiles.iter_mut().find(|p| p.id == id)
        } else {
            self.composio_profiles.first_mut()
        }
    }

    /// Hobbes' home profile, if it still names a configured profile.
    pub fn home_profile_id(&self) -> Option<&str> {
        self.home_composio_profile
            .as_deref()
            .filter(|id| self.composio_profiles.iter().any(|p| p.id == *id))
    }

    /// Resolve a profile ID to its human-readable name.
    /// Returns None if the ID doesn't match any profile.
    pub fn profile_name_for_id(&self, id: &str) -> Option<&str> {
        self.composio_profiles
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.as_str())
    }

    /// Resolve a session's composio_profile (ID) to its display name,
    /// with fallback to the global active profile name.
    pub fn resolve_session_profile_display_name(
        &self,
        session_profile_id: Option<&str>,
    ) -> Option<String> {
        session_profile_id
            .and_then(|id| self.profile_name_for_id(id))
            .map(|n| n.to_string())
            .or_else(|| self.get_active_profile().map(|p| p.name.clone()))
    }

    /// Add a new Composio profile
    pub fn add_profile(&mut self, profile: ComposioProfile) {
        // Ensure unique name
        let existing_names: Vec<_> = self.composio_profiles.iter().map(|p| &p.name).collect();
        let mut name = profile.name.clone();
        let mut counter = 1;
        while existing_names.contains(&&name) {
            name = format!("{} ({})", profile.name, counter);
            counter += 1;
        }

        let mut new_profile = profile;
        new_profile.name = name;

        // Auto-generate user_id if not set:
        // - Inherit from first existing profile if available
        // - Otherwise generate a new lowercase UUID
        if new_profile.user_id.is_none() {
            new_profile.user_id = self
                .composio_profiles
                .first()
                .and_then(|p| p.user_id.clone())
                .or_else(|| Some(uuid::Uuid::new_v4().to_string().to_lowercase()));
        }

        // Ensure ID is set
        if new_profile.id.is_empty() {
            new_profile.id = Uuid::new_v4().to_string();
        }

        // Capture the ID before moving ownership
        let new_id = new_profile.id.clone();
        self.composio_profiles.push(new_profile);

        // Always activate newly added profiles so the UI switches to them
        self.active_composio_profile = Some(new_id);
    }

    /// Remove a Composio profile by its stable ID.
    pub fn remove_profile(&mut self, id: &str) {
        self.composio_profiles.retain(|p| p.id != id);

        // If we removed the active profile, reset to first available
        if self.active_composio_profile.as_deref() == Some(id) {
            self.active_composio_profile = self.composio_profiles.first().map(|p| p.id.clone());
        }
    }

    /// Migrate legacy single Composio settings to a profile
    #[allow(dead_code)]
    pub fn migrate_legacy_composio_settings(&mut self) {
        // Only migrate if we have legacy settings and no profiles yet
        let has_legacy = self.composio_base_url.is_some()
            || self.composio_entity_id.is_some()
            || self.composio_user_id.is_some()
            || self.composio_api_key.is_some();

        if has_legacy && self.composio_profiles.is_empty() {
            tracing::info!("Migrating legacy Composio settings to profile...");
            let profile = ComposioProfile {
                id: Uuid::new_v4().to_string(),
                name: "Default".to_string(),
                base_url: self.composio_base_url.take(),
                entity_id: self.composio_entity_id.take(),
                user_id: self.composio_user_id.take(),
                api_key: self.composio_api_key.take(),
                toolkit_configs: Vec::new(),
                color: default_profile_color(),
                chrome_profile_directory: None,
                retained_curation: HashMap::new(),
                personal: false,
            };
            let profile_id = profile.id.clone();
            self.add_profile(profile);
            self.active_composio_profile = Some(profile_id);
        }
    }

    /// Migrate `active_composio_profile` from name-based to ID-based.
    /// Existing settings may store the profile *name* instead of the stable *id*.
    /// This checks: if the value doesn't match any profile ID but does match a name, swap it.
    pub fn migrate_active_profile_name_to_id(&mut self) {
        if let Some(ref current_value) = self.active_composio_profile {
            // Already matches an ID — nothing to do
            if self
                .composio_profiles
                .iter()
                .any(|p| &p.id == current_value)
            {
                return;
            }
            // Try matching by name instead
            if let Some(profile) = self
                .composio_profiles
                .iter()
                .find(|p| &p.name == current_value)
            {
                let id = profile.id.clone();
                tracing::info!(
                    "Migrating active_composio_profile from name '{}' to id '{}'",
                    current_value,
                    id
                );
                self.active_composio_profile = Some(id);
            }
        }
    }

    /// Ensure chat_model is synced to a configured slot.
    /// If the current chat_model doesn't match any non-empty slot, set it to slot 1's model.
    pub fn sync_chat_model_to_slots(&mut self) {
        let slots = self.active_model_slots();
        let non_empty_slots: Vec<&String> = slots.iter().filter(|s| !s.is_empty()).collect();
        if non_empty_slots.is_empty() {
            return;
        }

        match self.active_llm {
            LlmProvider::Gemini => {
                let in_a_slot = non_empty_slots
                    .iter()
                    .any(|s| **s == self.gemini_config.chat_model);
                if !in_a_slot {
                    self.gemini_config.chat_model = non_empty_slots[0].clone();
                }
            }
            LlmProvider::OpenAiCompat => {
                let in_a_slot = non_empty_slots
                    .iter()
                    .any(|s| **s == self.openai_compat_config.model);
                if !in_a_slot {
                    self.openai_compat_config.model = non_empty_slots[0].clone();
                }
            }
            LlmProvider::Claude => {
                let in_a_slot = non_empty_slots
                    .iter()
                    .any(|s| **s == self.claude_config.model);
                if !in_a_slot {
                    self.claude_config.model = non_empty_slots[0].clone();
                }
            }
        }
    }

    /// Seed default Claude quick-switch slots when none are assigned.
    /// Non-destructive: only fills when every slot is empty (covers a missing,
    /// empty, or all-blank persisted vec). If any slot holds a model, the
    /// configuration is left untouched. Call this AFTER `sync_chat_model_to_slots`
    /// so a user's active chat model is never reset by the seeded slots.
    pub fn seed_default_claude_slots_if_empty(&mut self) {
        let has_any = self
            .claude_config
            .model_slots
            .iter()
            .any(|s| !s.is_empty());
        if !has_any {
            self.claude_config.model_slots =
                crate::llm::config::default_claude_model_slots();
            tracing::info!("Seeded default Claude quick-switch slots (none were set).");
        }
    }

    /// Ensure all profiles have a valid UUID.
    /// If an ID is missing or empty, generate a new one.
    pub fn ensure_profile_ids(&mut self) {
        for profile in &mut self.composio_profiles {
            if profile.id.is_empty() {
                profile.id = Uuid::new_v4().to_string();
                tracing::info!(
                    "Migrated profile '{}' with new ID: {}",
                    profile.name,
                    profile.id
                );
            }
        }
        // Save is handled by the caller (load)
    }
}
fn default_max_tool_output_length() -> usize {
    8000
}

fn default_max_active_tool_output_length() -> usize {
    500_000 // ~125k tokens, well within 1M limit but high enough for most data
}

fn default_max_summary_chars() -> usize {
    4000 // ~1000 tokens
}

fn default_max_entity_count() -> usize {
    50
}

fn default_skill_idle_turns() -> usize {
    6
}

fn default_tool_result_budget_ratio() -> f64 {
    0.30
}

/// Default chars/token ratio. 3.0 balances English prose (~4 chars/token) with
/// JSON/code-heavy content (~2.5 chars/token). Intentionally conservative to
/// prevent "Prompt Too Large" errors on small context models (16K–32K).
pub const DEFAULT_CHARS_PER_TOKEN: f64 = 3.0;

/// Fully-resolved context tuning values (no Options — all guaranteed).
/// Created by `Settings::effective_context_tuning()` which cascades:
/// Provider preset → Global settings → Compiled defaults.
pub struct ResolvedContextTuning {
    pub chat_history_length: usize,
    pub max_tool_output_length: usize,
    pub max_active_tool_output_length: usize,
    pub max_summary_chars: usize,
    pub max_entity_count: usize,
    /// When true, convert tool results from JSON to compact markdown.
    /// Reduces token usage for models with small context windows.
    pub compact_tool_results: bool,
    pub tool_result_budget_ratio: f64,
    pub active_result_budget_ratio: f64,
    pub context_safety_margin: f64,
    pub system_prompt_budget_ratio: f64,
    /// Characters per token ratio for context budget calculations.
    /// English prose ≈ 4.0, CJK/code-heavy ≈ 2.0.
    pub chars_per_token: f64,
}

fn default_true() -> bool {
    true
}

#[derive(Clone)]
pub struct SettingsManager {
    settings_path: PathBuf,
}

/// Atomically write `bytes` to `target` by staging a temp file in the same
/// directory, fsyncing it, then replacing the target in a single rename.
///
/// This mirrors the session-persistence pattern (P-009). Plain `fs::write`
/// truncates the file in place, which is neither atomic nor resilient on
/// Windows: a concurrent reader/writer (overlapping save tasks, an AV scanner,
/// or the search indexer holding a handle) can observe or produce a
/// half-written `settings.json`, which then fails to deserialize and silently
/// reverts to defaults on the next launch. The rename is atomic on both Unix
/// and Windows (`MoveFileExW` with replace-existing); the short retry rides out
/// transient Windows sharing violations.
fn write_atomic(
    target: &std::path::Path,
    dir: &std::path::Path,
    bytes: &[u8],
) -> Result<(), std::io::Error> {
    use std::io::Write;

    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..3u32 {
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        match temp.persist(target) {
            Ok(_) => return Ok(()),
            Err(e) => {
                tracing::warn!(
                    "Atomic settings write attempt {} failed: {}",
                    attempt + 1,
                    e.error
                );
                last_err = Some(e.error);
                std::thread::sleep(std::time::Duration::from_millis(50 * (attempt + 1) as u64));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("atomic settings write failed")))
}

impl SettingsManager {
    pub fn new(settings_path: PathBuf) -> Self {
        Self { settings_path }
    }

    pub fn load(&self) -> Settings {
        if !self.settings_path.exists() {
            let default_settings = Settings::default();
            // Attempt to save the default settings on first load
            if self.save(&default_settings).is_err() {
                tracing::error!("Failed to save default settings on initial load.");
            }
            return default_settings;
        }

        let content = match fs::read_to_string(&self.settings_path) {
            Ok(c) => c,
            Err(_) => return Settings::default(),
        };

        // First, try to deserialize directly. If it works, we're done.
        if let Ok(mut settings) = serde_json::from_str::<Settings>(&content) {
            settings.migrate_legacy_composio_settings();
            settings.ensure_profile_ids();
            // Happy-path migration: JSON deserialized cleanly but active_composio_profile
            // may still hold a legacy profile *name*. Convert it to a stable *id*.
            // This also runs in the fallback path below (L894) for the same reason — both
            // paths must independently guarantee the value is ID-based before the app boots.
            settings.migrate_active_profile_name_to_id();
            settings.sync_chat_model_to_slots();
            settings.seed_default_claude_slots_if_empty();
            let migrated_llm = settings.migrate_legacy_llm_config();
            let migrated_calendar = settings.migrate_legacy_calendar_profile();
            // After the connector migration, so every Gemini connector exists.
            let seeded_carbon = settings.seed_gemini_4_carbon_slot() | settings.seed_gemini_4_nov_slots()
                | settings.seed_gemini_helium_slot();
            let dropped_flow_rules = settings.drop_legacy_flow_trust_rules();
            if (migrated_llm || migrated_calendar || seeded_carbon || dropped_flow_rules) && self.save(&settings).is_err() {
                tracing::error!("Failed to persist migrated settings.");
            }
            return settings;
        }

        // If direct deserialization fails, try a field-by-field migration.
        tracing::warn!("Failed to deserialize settings directly, attempting migration...");
        let mut settings = Settings::default();
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&content) {
            if let Some(active_llm_val) = value.get("active_llm") {
                if let Ok(active_llm) = serde_json::from_value(active_llm_val.clone()) {
                    settings.active_llm = active_llm;
                }
            }
            if let Some(openai_val) = value.get("openai_compat_config") {
                if let Ok(config) = serde_json::from_value(openai_val.clone()) {
                    settings.openai_compat_config = config;
                }
            }
            if let Some(claude_val) = value.get("claude_config") {
                if let Ok(config) = serde_json::from_value(claude_val.clone()) {
                    settings.claude_config = config;
                }
            }
            if let Some(gemini_config_val) = value.get("gemini_config") {
                if let Ok(gemini_config) = serde_json::from_value(gemini_config_val.clone()) {
                    settings.gemini_config = gemini_config;
                }
            }
            // For backwards compatibility, migrate old fields if gemini_config doesn't exist
            else {
                if let Some(chat_model) = value.get("chat_model").and_then(|v| v.as_str()) {
                    settings.gemini_config.chat_model = chat_model.to_string();
                }
                if let Some(summary_model) = value.get("summary_model").and_then(|v| v.as_str()) {
                    settings.gemini_config.summary_model = summary_model.to_string();
                }
                if let Some(slots) = value.get("model_slots").and_then(|v| v.as_array()) {
                    let slots_vec: Vec<String> = slots
                        .iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect();
                    if !slots_vec.is_empty() {
                        settings.gemini_config.model_slots = slots_vec;
                    }
                }
            }
            if let Some(persona) = value.get("persona").and_then(|v| v.as_str()) {
                settings.persona = persona.to_string();
            }
            if let Some(user_name) = value.get("user_name").and_then(|v| v.as_str()) {
                settings.user_name = Some(user_name.to_string());
            }
            if let Some(project_folder) = value.get("project_folder").and_then(|v| v.as_str()) {
                settings.project_folder = Some(project_folder.to_string());
            }
            if let Some(history_len) = value.get("chat_history_length").and_then(|v| v.as_u64()) {
                settings.chat_history_length = history_len as usize;
            }
            if let Some(show_tray) = value.get("show_tray_icon").and_then(|v| v.as_bool()) {
                settings.show_tray_icon = show_tray;
            }
            if let Some(hotkey) = value.get("global_hotkey").and_then(|v| v.as_str()) {
                settings.hotkeys.toggle_tray = hotkey.to_string();
            }
            // Note: Complex nested structs like permission_settings are harder to migrate
            // field-by-field and will fall back to default if they fail to parse.
            if let Some(perms) = value.get("permission_settings") {
                if let Ok(mut permission_settings) =
                    serde_json::from_value::<PermissionSettings>(perms.clone())
                {
                    // Manual migration for mcp_server_permissions if it was somehow skipped by serde default
                    if permission_settings.mcp_server_permissions.is_empty() {
                        if let Some(mcp_perms) = perms.get("mcp_server_permissions") {
                            if let Ok(map) = serde_json::from_value(mcp_perms.clone()) {
                                permission_settings.mcp_server_permissions = map;
                            }
                        }
                    }
                    settings.permission_settings = permission_settings;
                }
            }
            if let Some(source) = value.get("preferred_mcp_source") {
                if let Ok(source) = serde_json::from_value(source.clone()) {
                    settings.preferred_mcp_source = source;
                }
            }
            if let Some(url) = value.get("composio_base_url").and_then(|v| v.as_str()) {
                settings.composio_base_url = Some(url.to_string());
            }
            if let Some(entity_id) = value.get("composio_entity_id").and_then(|v| v.as_str()) {
                settings.composio_entity_id = Some(entity_id.to_string());
            }
            if let Some(len) = value.get("max_tool_output_length").and_then(|v| v.as_u64()) {
                settings.max_tool_output_length = len as usize;
            }
            if let Some(len) = value
                .get("max_active_tool_output_length")
                .and_then(|v| v.as_u64())
            {
                settings.max_active_tool_output_length = len as usize;
            }
            if let Some(uid) = value.get("composio_user_id").and_then(|v| v.as_str()) {
                settings.composio_user_id = Some(uid.to_string());
            }

            // AUTO-MIGRATION: the summary model's first default,
            // "gemini-1.5-flash-latest", was shut down; move it to the
            // current default.
            if settings.gemini_config.summary_model == "gemini-1.5-flash-latest" {
                let current = crate::llm::config::GeminiConfig::default().summary_model;
                tracing::info!("Migrating shut-down summary_model to {current}");
                settings.gemini_config.summary_model = current;
            }
        }

        // Migration: Ensure all composio profiles have an ID
        // This backfills UUIDs for existing profiles that were created before the 'id' field existed.
        settings.ensure_profile_ids();
        // Fallback-path migration: field-by-field reconstruction may still leave
        // active_composio_profile as a legacy name. Defensively convert to ID here too.
        // (Mirrors the happy-path call at L793.)
        settings.migrate_active_profile_name_to_id();
        settings.migrate_legacy_llm_config();
        settings.migrate_legacy_calendar_profile();
        settings.drop_legacy_flow_trust_rules();

        // After migrating, save the repaired settings file for the next run.
        if self.save(&settings).is_err() {
            tracing::error!("Failed to save migrated settings.");
        }

        settings.sync_chat_model_to_slots();
        settings.seed_default_claude_slots_if_empty();
        settings
    }

    pub fn save(&self, settings: &Settings) -> Result<(), std::io::Error> {
        let content = serde_json::to_string_pretty(settings)?;
        let parent = self.settings_path.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "settings path has no parent directory",
            )
        })?;
        fs::create_dir_all(parent)?;

        // Safety net: backup before overwrite to guard against deserialization regressions.
        if self.settings_path.exists() {
            let backup_path = self.settings_path.with_extension("json.bak");
            if let Err(e) = fs::copy(&self.settings_path, &backup_path) {
                tracing::warn!("Failed to create settings backup: {}", e);
            }
        }

        write_atomic(&self.settings_path, parent, content.as_bytes())
    }

    pub fn save_async(
        &self,
        settings: Settings,
        error_signal: Option<dioxus::prelude::Signal<Option<String>>>,
    ) {
        let manager = self.clone();
        crate::async_persist::persist_async(
            move || manager.save(&settings),
            "settings",
            error_signal,
        );
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum SettingsTab {
    General,
    Hobbes,
    Mcp,
    Behavior,
    Planner,
    Data,
    Permissions,
    Hotkeys,
    Credentials,
    Skills,
    About,
    ImageGen,
    Fleet,
    Terminal,
}

impl Default for SettingsTab {
    fn default() -> Self {
        Self::General
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UiState {
    pub settings_panel_width: f64,
    /// Planner view column widths (px), user-resizable like the sidebars.
    #[serde(default = "default_planner_left_width")]
    pub planner_left_width: f64,
    #[serde(default = "default_planner_today_width")]
    pub planner_today_width: f64,
    /// Per-list display order (sort lens + grouping), keyed by the planner's
    /// `list_key()`: "today", "upcoming", "inbox", …, or "project:{id}".
    /// Missing = Manual. A view preference, never written to the todos.
    #[serde(default)]
    pub planner_list_orders: std::collections::HashMap<String, crate::todo::views::ListOrder>,
    /// The Today rail's visible time range (preset or custom). Missing = Workday.
    #[serde(default)]
    pub planner_rail_view: Option<crate::components::planner_range::RailView>,
    /// Default state for tool call Arguments section (expanded or collapsed)
    #[serde(default = "default_true", alias = "show_tool_arguments")]
    pub default_tool_arguments_open: bool,
    /// Default state for tool call Response section (expanded or collapsed)
    #[serde(default, alias = "show_tool_response")]
    pub default_tool_response_open: bool,
    /// Default state for tool call Thinking Process section (expanded or collapsed)
    #[serde(default, alias = "show_tool_thought")]
    pub default_tool_thought_open: bool,
    /// Default state for skill call Arguments section (expanded or collapsed)
    #[serde(default = "default_true")]
    pub default_skill_arguments_open: bool,
    /// Default state for skill call Response section (expanded or collapsed)
    #[serde(default = "default_true")]
    pub default_skill_response_open: bool,
    /// Default state for skill Instructions section (expanded or collapsed)
    #[serde(default)]
    pub default_skill_instructions_open: bool,
    /// MCP servers that are unloaded (tools hidden from AI)
    #[serde(default)]
    pub unloaded_mcp_servers: Vec<String>,
    /// MCP servers in on-demand mode (tools discoverable via MCP_LOAD_SERVER_TOOLS meta-tool)
    #[serde(default)]
    pub on_demand_mcp_servers: Vec<String>,
    /// Last active tab in Settings Panel
    #[serde(default)]
    pub active_settings_tab: SettingsTab,
    /// Whether LLM config section is collapsed
    #[serde(default)]
    pub llm_config_collapsed: bool,
    /// Whether MCP instructions are collapsed
    #[serde(default)]
    pub mcp_instructions_collapsed: bool,
    /// Whether the Composio toolkit config panel is expanded
    #[serde(default)]
    pub composio_toolkit_expanded: bool,
    /// Whether to show the session cost icon in the chat bar
    #[serde(default = "default_true")]
    pub show_session_cost_icon: bool,
    /// What token/cost info to display: "all", "tokens", "cost", "none"
    #[serde(default = "default_token_display_mode")]
    pub token_display_mode: String,

    // Feature Toggles (Chat Bar Icons)
    #[serde(default = "default_true")]
    pub show_history_icon: bool,
    #[serde(default = "default_true")]
    pub show_mcp_icon: bool,
    #[serde(default = "default_true")]
    pub show_profile_selector: bool,
    /// Whether to show the LLM provider picker in the chat bar
    #[serde(default = "default_true")]
    pub show_provider_selector: bool,
    #[serde(default = "default_true")]
    pub show_attachments_icon: bool,
    #[serde(default = "default_true")]
    pub show_model_selector: bool,
    #[serde(default = "default_true")]
    pub show_planner_icon: bool,
    #[serde(default = "default_true")]
    pub show_fleet_icon: bool,
    /// Whether model quick-switch slots section is expanded in settings
    #[serde(default = "default_true")]
    pub show_model_slots: bool,
    /// Slug of the toolkit currently selected for BYOA credential setup
    #[serde(default)]
    pub selected_byoa_slug: Option<String>,
    /// Currently open session tabs (list of session IDs)
    #[serde(default)]
    pub open_tabs: Vec<String>,
    /// Currently focused tab index (0-based)
    #[serde(default)]
    pub active_tab_index: usize,
    /// App-view tabs (planner/fleet) survive restarts: whether each tab is
    /// in the strip, and whether it was the focused view at exit.
    #[serde(default)]
    pub planner_tab_open: bool,
    #[serde(default)]
    pub planner_active: bool,
    #[serde(default)]
    pub fleet_tab_open: bool,
    #[serde(default)]
    pub fleet_active: bool,
    /// Show open tabs as a vertical list in a left sidebar instead of the
    /// top strip (which then keeps only the app chrome). Off = the strip.
    /// On by default since v0.12.2 (see `tabs_sidebar_default_applied`).
    #[serde(default = "default_true")]
    pub tabs_as_sidebar: bool,
    /// One-time marker for the v0.12.2 switch to side tabs by default.
    /// `tabs_as_sidebar` always serialises, so a saved `false` can't tell
    /// "chose the top strip" from "never touched it" (pre-release builds
    /// saved the old default). A file without this marker is flipped to the
    /// sidebar once on load ([`UiState::apply_tab_layout_default`]); from
    /// then on the saved choice is the user's and is kept.
    #[serde(default)]
    pub tabs_sidebar_default_applied: bool,
    /// The tab sidebar's display order (sort lens + grouping). A view
    /// preference, never written to `open_tabs`. Missing = open order.
    #[serde(default)]
    pub tab_sidebar_order: crate::tab_list::TabListOrder,
    /// The tab sidebar's full width (px, 180–400). Kept while the sidebar is
    /// railed — by the user or by the layout solver — so it comes back.
    #[serde(default = "default_tab_sidebar_width")]
    pub tab_sidebar_width: f64,
    /// The user snapped the tab sidebar to its 48px emoji rail. The layout
    /// solver's automatic rail is temporary and never written here.
    #[serde(default)]
    pub tab_sidebar_railed: bool,
    /// Show a small "Tidy tabs?" pill in the sidebar header once more than
    /// `tidy_tabs_threshold` tabs are open. Off = tidy only when asked.
    #[serde(default)]
    pub tidy_tabs_nudge: bool,
    /// Open-tab count above which the nudge appears.
    #[serde(default = "default_tidy_tabs_threshold")]
    pub tidy_tabs_threshold: usize,
}

fn default_tidy_tabs_threshold() -> usize {
    20
}

fn default_token_display_mode() -> String {
    "all".to_string()
}

fn default_tab_sidebar_width() -> f64 {
    crate::layout_budget::SIDEBAR_DEFAULT_WIDTH
}

fn default_planner_left_width() -> f64 {
    208.0
}

fn default_planner_today_width() -> f64 {
    320.0
}

impl UiState {
    /// The one-time v0.12.2 migration to side tabs by default: a state saved
    /// before the marker existed moves to the sidebar and gets the marker.
    /// Returns whether anything changed (the caller saves). A user who picks
    /// the top strip afterwards keeps it — the marker is already set.
    pub fn apply_tab_layout_default(&mut self) -> bool {
        if self.tabs_sidebar_default_applied {
            return false;
        }
        self.tabs_as_sidebar = true;
        self.tabs_sidebar_default_applied = true;
        true
    }

    /// Drop saved list orders for projects that no longer exist. Leftover
    /// keys are harmless; this just keeps ui_state.json from accreting them.
    pub fn prune_planner_list_orders(&mut self, live_project_ids: &[&str]) {
        self.planner_list_orders.retain(|key, _| match key.strip_prefix("project:") {
            Some(id) => live_project_ids.contains(&id),
            None => true,
        });
    }
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            settings_panel_width: 420.0, // Comfortable width for 1440px window
            planner_left_width: default_planner_left_width(),
            planner_today_width: default_planner_today_width(),
            planner_list_orders: std::collections::HashMap::new(),
            planner_rail_view: None,
            default_tool_arguments_open: true,
            default_tool_response_open: false,
            default_tool_thought_open: false,
            default_skill_arguments_open: true,
            default_skill_response_open: true,
            default_skill_instructions_open: true,
            unloaded_mcp_servers: Vec::new(),
            on_demand_mcp_servers: Vec::new(),
            active_settings_tab: SettingsTab::default(),
            llm_config_collapsed: false,
            open_tabs: Vec::new(),
            active_tab_index: 0,
            planner_tab_open: false,
            planner_active: false,
            fleet_tab_open: false,
            fleet_active: false,
            tabs_as_sidebar: true,
            tabs_sidebar_default_applied: true,
            tab_sidebar_order: crate::tab_list::TabListOrder::default(),
            tab_sidebar_width: default_tab_sidebar_width(),
            tab_sidebar_railed: false,
            tidy_tabs_nudge: false,
            tidy_tabs_threshold: default_tidy_tabs_threshold(),
            mcp_instructions_collapsed: false,
            composio_toolkit_expanded: false,
            selected_byoa_slug: None,
            show_session_cost_icon: true,
            token_display_mode: "all".to_string(),
            show_history_icon: true,
            show_mcp_icon: true,
            show_profile_selector: true,
            show_provider_selector: true,
            show_attachments_icon: true,
            show_model_selector: true,
            show_planner_icon: true,
            show_fleet_icon: true,
            show_model_slots: true,
        }
    }
}

#[derive(Clone)]
pub struct UiStateManager {
    state_path: PathBuf,
}

impl UiStateManager {
    pub fn new(state_path: PathBuf) -> Self {
        Self { state_path }
    }

    pub fn load(&self) -> UiState {
        if !self.state_path.exists() {
            let default_state = UiState::default();
            if self.save(&default_state).is_err() {
                tracing::error!("Failed to save default UI state on initial load.");
            }
            return default_state;
        }

        let content = match fs::read_to_string(&self.state_path) {
            Ok(c) => c,
            Err(_) => return UiState::default(),
        };

        let mut state: UiState = serde_json::from_str(&content).unwrap_or_else(|e| {
            tracing::error!("Failed to deserialize UI state, using default: {}", e);
            UiState::default()
        });
        if state.apply_tab_layout_default() {
            tracing::info!("UI state: switched to side tabs (the new default), once");
            if let Err(e) = self.save(&state) {
                tracing::warn!("Failed to save migrated UI state: {}", e);
            }
        }
        state
    }

    pub fn save(&self, state: &UiState) -> Result<(), std::io::Error> {
        let content = serde_json::to_string_pretty(state)?;
        if let Some(parent) = self.state_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&self.state_path, content)
    }

    pub fn save_async(
        &self,
        state: UiState,
        error_signal: Option<dioxus::prelude::Signal<Option<String>>>,
    ) {
        let manager = self.clone();
        crate::async_persist::persist_async(move || manager.save(&state), "UI state", error_signal);
    }
}

// ============================================================================
// CHROME PROFILE DISCOVERY
// ============================================================================

/// Information about a discovered Chrome browser profile
#[derive(Clone, Debug)]
pub struct ChromeProfileInfo {
    /// Chrome's internal directory name (e.g., "Default", "Profile 1")
    /// This is the value passed to --profile-directory
    pub dir_name: String,
    /// User-set display name (e.g., "pugetsystems.com")
    pub display_name: String,
    /// Google account email (e.g., "dmoore@pugetsystems.com")
    pub email: Option<String>,
}

/// Discover installed Chrome profiles by reading the Local State file.
/// Returns an empty vec if Chrome is not installed or Local State is unreadable.
///
/// TODO(dustmoo): This is called synchronously in the settings panel on every render
/// when the Chrome Profile dropdown is open — a pattern violation (filesystem I/O on the
/// main thread). Cache the results in a signal or lazy_static and invalidate on
/// settings panel open/close. Low-priority: Chrome's Local State is small (~10KB).
pub fn discover_chrome_profiles() -> Vec<ChromeProfileInfo> {
    let local_state_path = {
        #[cfg(target_os = "macos")]
        {
            dirs::home_dir()
                .map(|h| h.join("Library/Application Support/Google/Chrome/Local State"))
        }
        #[cfg(target_os = "windows")]
        {
            dirs::data_local_dir().map(|d| d.join("Google/Chrome/User Data/Local State"))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            dirs::config_dir().map(|c| c.join("google-chrome/Local State"))
        }
    };

    let Some(path) = local_state_path else {
        tracing::debug!("Could not determine Chrome Local State path");
        return Vec::new();
    };

    let content = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("Could not read Chrome Local State: {}", e);
            return Vec::new();
        }
    };

    let json: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => {
            tracing::debug!("Could not parse Chrome Local State: {}", e);
            return Vec::new();
        }
    };

    let Some(info_cache) = json
        .get("profile")
        .and_then(|p| p.get("info_cache"))
        .and_then(|ic| ic.as_object())
    else {
        tracing::debug!("No profile.info_cache in Chrome Local State");
        return Vec::new();
    };

    let mut profiles: Vec<ChromeProfileInfo> = info_cache
        .iter()
        .map(|(dir_name, info)| {
            let display_name = info
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(dir_name)
                .to_string();
            let email = info
                .get("user_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            ChromeProfileInfo {
                dir_name: dir_name.clone(),
                display_name,
                email,
            }
        })
        .collect();

    // Sort: Default first, then alphabetically by display name
    profiles.sort_by(|a, b| {
        if a.dir_name == "Default" {
            std::cmp::Ordering::Less
        } else if b.dir_name == "Default" {
            std::cmp::Ordering::Greater
        } else {
            a.display_name.cmp(&b.display_name)
        }
    });

    tracing::debug!("Discovered {} Chrome profiles", profiles.len());
    profiles
}

#[cfg(test)]
mod tests {
    #[test]
    fn heartbeat_workdays_helper() {
        let d = |day| chrono::NaiveDate::from_ymd_opt(2026, 10, day).unwrap(); // 22 Thu, 24 Sat, 25 Sun
        let mut s = Settings::default();
        assert!(s.is_heartbeat_workday(d(22)));
        assert!(!s.is_heartbeat_workday(d(24)) && !s.is_heartbeat_workday(d(25)));
        s.heartbeat_workdays = vec![1, 6, 7];
        assert!(s.is_heartbeat_workday(d(24)) && s.is_heartbeat_workday(d(25)));
        assert!(!s.is_heartbeat_workday(d(22)));
        s.heartbeat_workdays.clear();
        assert!(!s.is_heartbeat_workday(d(22)));
    }

    #[test]
    fn heartbeat_schedule_defaults_when_missing() {
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        let o = v.as_object_mut().unwrap();
        for k in [
            "heartbeat_workdays",
            "heartbeat_brief_start",
            "heartbeat_brief_meetings",
            "heartbeat_brief_end",
            "heartbeat_days_off",
        ] {
            assert!(o.remove(k).is_some(), "{k}");
        }
        let s: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(s.heartbeat_workdays, vec![1, 2, 3, 4, 5]);
        assert!(s.heartbeat_brief_start && s.heartbeat_brief_meetings && s.heartbeat_brief_end);
        assert_eq!(s.heartbeat_days_off, HeartbeatDaysOff::MeetingsAndUrgent);
        let j = serde_json::to_string(&HeartbeatDaysOff::MeetingsOnly).unwrap();
        assert_eq!(j, "\"meetings_only\"");
    }

    fn settings_with_connector() -> Settings {
        let mut s = Settings::default();
        if s.llm_connectors.is_empty() {
            s.add_connector("Gemini", ProviderInstanceConfig::default_for(LlmProvider::Gemini))
                .unwrap();
        }
        s
    }

    #[test]
    fn voice_roles_legacy_json_is_chat_only() {
        let s0 = settings_with_connector();
        let mut v = serde_json::to_value(&s0.llm_connectors[0]).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("roles");
        o.remove("voice");
        let inst: ProviderInstance = serde_json::from_value(v).unwrap();
        assert!(inst.roles.chat && !inst.roles.voice);
        assert!(inst.voice.is_none());

        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("voice");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(s.voice, VoiceSettings::default());
    }

    #[test]
    fn voice_end_of_turn_defaults_and_clamps() {
        // Settings saved before the field existed load with the default.
        let mut v = serde_json::to_value(VoiceSettings::default()).unwrap();
        v.as_object_mut().unwrap().remove("end_of_turn_ms");
        let mut vs: VoiceSettings = serde_json::from_value(v).unwrap();
        assert_eq!(vs.end_of_turn_ms, 900);
        assert_eq!(vs.end_of_turn(), 900);
        vs.end_of_turn_ms = 50;
        assert_eq!(vs.end_of_turn(), 300);
        vs.end_of_turn_ms = 10_000;
        assert_eq!(vs.end_of_turn(), 3000);
    }

    #[test]
    fn voice_connector_ignores_non_voice_role() {
        let mut s = settings_with_connector();
        let id = s.llm_connectors[0].id.clone();
        s.voice.connector_id = Some(id.clone());
        assert!(s.voice_connector().is_none());
        s.connector_by_id_mut(&id).unwrap().roles.voice = true;
        assert_eq!(s.voice_connector().map(|c| c.id.clone()), Some(id));
        s.voice.connector_id = Some("missing".into());
        assert!(s.voice_connector().is_none());
    }

    #[test]
    fn chat_and_voice_connectors_filter_by_role() {
        let mut s = settings_with_connector();
        let id = s.llm_connectors[0].id.clone();
        assert_eq!(s.chat_connectors().count(), s.llm_connectors.len());
        assert_eq!(s.voice_connectors().count(), 0);
        {
            let c = s.connector_by_id_mut(&id).unwrap();
            c.roles.chat = false;
            c.roles.voice = true;
        }
        assert!(s.chat_connectors().all(|c| c.id != id));
        assert_eq!(s.voice_connectors().count(), 1);
    }

    #[test]
    fn voice_settings_round_trip() {
        let mut s = settings_with_connector();
        s.voice.enabled = true;
        s.voice.hotkey = "Ctrl+Space".into();
        s.voice.connector_id = Some("x".into());
        {
            let c = &mut s.llm_connectors[0];
            c.roles.voice = true;
            c.voice = Some(VoiceProfile {
                model: "m".into(),
                voice_name: Some("Puck".into()),
                language: Some("en-US".into()),
            });
        }
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.voice, s.voice);
        assert_eq!(back.llm_connectors[0].roles, s.llm_connectors[0].roles);
        assert_eq!(back.llm_connectors[0].voice, s.llm_connectors[0].voice);
    }

    use super::*;

    #[test]
    fn old_ui_state_without_tab_sidebar_fields_loads_defaults() {
        let state: UiState = serde_json::from_str(
            r#"{"settings_panel_width": 512.0, "tabs_as_sidebar": true}"#,
        )
        .unwrap();
        assert_eq!(state.tab_sidebar_width, 256.0);
        assert!(!state.tab_sidebar_railed);
        assert_eq!(state.settings_panel_width, 512.0);
        assert!(state.tabs_as_sidebar);

        let fresh = UiState::default();
        assert_eq!(fresh.tab_sidebar_width, 256.0);
        assert!(!fresh.tab_sidebar_railed);
    }

    #[test]
    fn tab_sidebar_fields_round_trip() {
        let state = UiState {
            tab_sidebar_width: 312.0,
            tab_sidebar_railed: true,
            ..UiState::default()
        };
        let back: UiState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(back.tab_sidebar_width, 312.0);
        assert!(back.tab_sidebar_railed);
    }

    #[test]
    fn ui_state_without_list_orders_loads_manual() {
        let mut state: UiState = serde_json::from_str(r#"{"settings_panel_width": 400.0}"#).unwrap();
        assert!(state.planner_list_orders.is_empty(), "missing field = every list Manual");

        use crate::todo::views::{ListOrder, SortKey};
        let sorted = ListOrder { key: SortKey::Priority, ..Default::default() };
        state.planner_list_orders.insert("today".into(), sorted);
        state.planner_list_orders.insert("project:gone".into(), sorted);
        state.planner_list_orders.insert("project:live".into(), sorted);
        let json = serde_json::to_string(&state).unwrap();
        let mut back: UiState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.planner_list_orders.get("today"), Some(&sorted));

        back.prune_planner_list_orders(&["live"]);
        assert!(back.planner_list_orders.contains_key("today"));
        assert!(back.planner_list_orders.contains_key("project:live"));
        assert!(!back.planner_list_orders.contains_key("project:gone"));
    }

    #[test]
    fn ui_state_without_tab_sidebar_fields_gets_side_tabs() {
        let state: UiState = serde_json::from_str(r#"{"settings_panel_width": 400.0}"#).unwrap();
        assert!(state.tabs_as_sidebar, "missing field = side tabs, the v0.12.2 default");
        assert!(state.tab_sidebar_order.is_manual());

        use crate::tab_list::{TabGroupBy, TabListOrder, TabSortKey};
        use crate::todo::views::SortDir;
        let mut state = state;
        state.tabs_as_sidebar = true;
        state.tab_sidebar_order = TabListOrder {
            key: TabSortKey::Recent,
            dir: SortDir::Desc,
            group: TabGroupBy::Project,
        };
        let back: UiState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert!(back.tabs_as_sidebar);
        assert_eq!(back.tab_sidebar_order, state.tab_sidebar_order);
    }

    #[test]
    fn fresh_installs_default_to_side_tabs_and_need_no_migration() {
        let mut fresh = UiState::default();
        assert!(fresh.tabs_as_sidebar);
        assert!(fresh.tabs_sidebar_default_applied);
        assert!(!fresh.apply_tab_layout_default(), "nothing to migrate");
    }

    #[test]
    fn a_pre_marker_top_strip_moves_to_side_tabs_once() {
        // Pre-release builds always saved the old default `false`.
        let mut state: UiState =
            serde_json::from_str(r#"{"settings_panel_width": 400.0, "tabs_as_sidebar": false}"#).unwrap();
        assert!(!state.tabs_sidebar_default_applied);
        assert!(state.apply_tab_layout_default());
        assert!(state.tabs_as_sidebar && state.tabs_sidebar_default_applied);

        // The user then picks the top strip: that choice survives reloads.
        state.tabs_as_sidebar = false;
        let mut back: UiState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert!(!back.apply_tab_layout_default());
        assert!(!back.tabs_as_sidebar, "an explicit top-strip choice after the switch is kept");
    }

    #[test]
    fn ui_state_manager_load_migrates_and_persists_the_side_tab_default() {
        let dir = std::env::temp_dir().join(format!("hobbes-ui-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ui_state.json");
        std::fs::write(&path, r#"{"settings_panel_width": 400.0, "tabs_as_sidebar": false}"#).unwrap();
        let manager = UiStateManager::new(path.clone());
        let loaded = manager.load();
        assert!(loaded.tabs_as_sidebar);
        let on_disk: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk["tabs_sidebar_default_applied"], serde_json::json!(true));

        // Choose the top strip, save, reload: kept.
        let mut chosen = loaded;
        chosen.tabs_as_sidebar = false;
        manager.save(&chosen).unwrap();
        assert!(!manager.load().tabs_as_sidebar);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_time_and_decisions_are_hidden_by_default() {
        let s = Settings::default();
        assert!(!s.experimental_agent_time);
        assert!(!s.agent_time_enabled());
        // The switch needs the planner as well.
        let mut on = Settings { experimental_agent_time: true, ..Settings::default() };
        assert!(on.agent_time_enabled());
        on.planner_enabled = false;
        assert!(!on.agent_time_enabled());
    }

    /// Every Claude model slug used to fall through `get_default_model_icon`'s
    /// generic fallbacks with no dedicated branch at all — silently plausible
    /// (a Sonnet slug matching "pro" never occurs, so it landed on the bare
    /// 🤖 default) rather than loudly broken, which is why it went unnoticed.
    #[test]
    fn claude_models_get_a_dedicated_icon_not_the_generic_fallback() {
        assert_eq!(get_default_model_icon("claude-fable-5-1"), "🎭");
        assert_eq!(get_default_model_icon("claude-opus-5"), "🧠");
        assert_eq!(get_default_model_icon("claude-sonnet-5"), "🎻");
        assert_eq!(get_default_model_icon("claude-haiku-4-5"), "🍃");
        // The legacy 4.x ladder must resolve the same way.
        assert_eq!(get_default_model_icon("claude-opus-4-8"), "🧠");
    }

    #[test]
    fn remove_toolkit_config_drops_matching_slug_case_insensitively() {
        let mut profile = ComposioProfile::default();
        for slug in ["gmail", "github", "slack"] {
            profile.toolkit_configs.push(ComposioToolkitConfig {
                slug: slug.to_string(),
                display_name: slug.to_string(),
                ..Default::default()
            });
        }
        profile.remove_toolkit_config("GMAIL"); // case-insensitive
        let remaining: Vec<&str> = profile
            .toolkit_configs
            .iter()
            .map(|c| c.slug.as_str())
            .collect();
        assert_eq!(remaining, vec!["github", "slack"]);
        // Removing a non-existent slug is a no-op.
        profile.remove_toolkit_config("notthere");
        assert_eq!(profile.toolkit_configs.len(), 2);
    }

    #[test]
    fn remove_toolkit_config_retains_curation_for_readd() {
        let mut profile = ComposioProfile::default();
        profile.toolkit_configs.push(ComposioToolkitConfig {
            slug: "gmail".to_string(),
            display_name: "Gmail".to_string(),
            enabled_tools: Some(vec!["GMAIL_FETCH_EMAILS".to_string()]),
            ..Default::default()
        });
        profile.toolkit_configs.push(ComposioToolkitConfig {
            slug: "github".to_string(),
            display_name: "GitHub".to_string(),
            ..Default::default()
        });

        // Curated toolkit: removal stashes its curation for a later re-add.
        profile.remove_toolkit_config("Gmail");
        assert!(profile.toolkit_configs.iter().all(|c| c.slug != "gmail"));
        assert_eq!(
            profile.retained_curation.get("gmail"),
            Some(&vec!["GMAIL_FETCH_EMAILS".to_string()])
        );

        // Uncurated toolkit: nothing to retain.
        profile.remove_toolkit_config("github");
        assert!(!profile.retained_curation.contains_key("github"));
    }

    #[test]
    fn seed_fills_empty_claude_slots() {
        let mut s = Settings::default();
        s.claude_config.model_slots = vec![]; // simulate a persisted empty vec
        s.seed_default_claude_slots_if_empty();
        assert_eq!(s.claude_config.model_slots.len(), 10);
        // Mirrors `ClaudeModel::DEFAULT_CHAT_SLUG` via
        // `default_claude_model_slots()` — kept as a literal here (rather
        // than importing the constant) precisely so a slug change is a
        // visible, reviewed diff in this test, not a silent pass-through.
        assert_eq!(s.claude_config.model_slots[0], "claude-opus-5-5");
    }

    #[test]
    fn seed_fills_all_blank_claude_slots() {
        let mut s = Settings::default();
        s.claude_config.model_slots = vec!["".to_string(); 10];
        s.seed_default_claude_slots_if_empty();
        assert!(!s.claude_config.model_slots[0].is_empty());
    }

    #[test]
    fn seed_preserves_user_assigned_slots() {
        let mut s = Settings::default();
        let mut slots = vec!["".to_string(); 10];
        slots[2] = "claude-haiku-4-5".to_string();
        s.claude_config.model_slots = slots.clone();
        s.seed_default_claude_slots_if_empty();
        // Any assigned slot means the configuration is left untouched.
        assert_eq!(s.claude_config.model_slots, slots);
    }

    #[test]
    fn write_atomic_creates_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("settings.json");

        write_atomic(&target, dir.path(), b"first").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "first");

        // Overwrite in place via atomic replace — new contents only.
        write_atomic(&target, dir.path(), b"second-and-longer").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "second-and-longer");

        // No stray temp files left behind.
        let count = fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(count, 1, "only settings.json should remain");
    }

    /// The old cross-company guard's trust rules (`profile-flow:…`) are
    /// dropped at load, once; every other rule, the pair list and the
    /// personal flag survive, and a second load changes nothing.
    #[test]
    fn load_drops_legacy_flow_trust_rules() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = SettingsManager::new(dir.path().join("settings.json"));
        let rule = |id: &str, server: &str| crate::context::permissions::TrustRule {
            id: id.into(),
            server: server.into(),
            tool: Some("GMAIL_SEND_EMAIL".into()),
            command_prefix: None,
            project_id: None,
            created_at: chrono::Utc::now(),
        };
        let mut settings = Settings::default();
        settings.permission_settings.trust_rules = vec![
            rule("keep-1", "composio-native:Puget"),
            rule("flow-1", "profile-flow:pg>cm"),
            rule("flow-2", "profile-flow:act>pg"),
            rule("flow-3", "profile-flow:ac+pg>local"),
            rule("keep-2", "hobbes-terminal"),
        ];
        settings.composio_profiles = vec![ComposioProfile { id: "pg".into(), personal: true, ..Default::default() }];
        assert!(settings.add_profile_flow("pg", "cm"));
        assert!(!settings.add_profile_flow("pg", "cm"), "deduplicated");
        assert!(!settings.add_profile_flow("cm", "cm"), "a profile never flows into itself");
        mgr.save(&settings).unwrap();

        let loaded = mgr.load();
        let ids: Vec<&str> = loaded.permission_settings.trust_rules.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["keep-1", "keep-2"]);
        assert_eq!(
            loaded.permission_settings.profile_flows,
            vec![crate::context::permissions::ProfileFlow { from: "pg".into(), to: "cm".into() }]
        );
        assert!(loaded.composio_profiles[0].personal);
        // Persisted, and idempotent.
        let again = mgr.load();
        assert_eq!(again.permission_settings.trust_rules, loaded.permission_settings.trust_rules);
        let mut twice = again.clone();
        assert!(!twice.drop_legacy_flow_trust_rules());
        assert!(twice.remove_profile_flow("pg", "cm"));
        assert!(!twice.remove_profile_flow("pg", "cm"));
    }

    #[test]
    fn settings_manager_save_load_roundtrip_repeats() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = SettingsManager::new(dir.path().join("settings.json"));

        let mut settings = Settings::default();
        settings.user_name = Some("Ada".to_string());
        mgr.save(&settings).unwrap();

        // The second save (previously the non-atomic + backup path) must persist
        // the new value rather than revert it — the Windows "doesn't save after
        // the first save" symptom.
        settings.user_name = Some("Grace".to_string());
        mgr.save(&settings).unwrap();

        assert_eq!(mgr.load().user_name.as_deref(), Some("Grace"));
    }

    // ========================================================================
    // Calendar subscription tests
    // ========================================================================

    #[test]
    fn calendar_subscription_crud() {
        let mut s = Settings::default();

        let id = s.add_calendar_subscription("Work", "#ff0000", CalendarSource::Ics {});
        // Duplicate names auto-suffix like connectors.
        let id2 = s.add_calendar_subscription("Work", "", CalendarSource::Ics {});
        assert_eq!(s.planner_calendar_subscriptions.len(), 2);
        let sub = s.calendar_subscription_by_id(&id).unwrap();
        assert_eq!(sub.name, "Work");
        assert_eq!(sub.color, "#ff0000");
        assert!(sub.enabled);
        let sub2 = s.calendar_subscription_by_id(&id2).unwrap();
        assert_eq!(sub2.name, "Work 2");
        assert_eq!(sub2.color, "#4f9cf9", "empty color falls back to the default");

        // Rename keeps names unique: colliding rename is a no-op.
        s.rename_calendar_subscription(&id2, "Work");
        assert_eq!(s.calendar_subscription_by_id(&id2).unwrap().name, "Work 2");
        s.rename_calendar_subscription(&id2, "  Personal  ");
        assert_eq!(s.calendar_subscription_by_id(&id2).unwrap().name, "Personal");
        s.rename_calendar_subscription(&id2, "   ");
        assert_eq!(s.calendar_subscription_by_id(&id2).unwrap().name, "Personal");

        assert!(s.remove_calendar_subscription(&id));
        assert!(!s.remove_calendar_subscription(&id), "already gone");
        assert!(s.calendar_subscription_by_id(&id).is_none());
        assert_eq!(s.planner_calendar_subscriptions.len(), 1);
    }

    #[test]
    fn calendar_source_serde_shape_is_tagged() {
        let ics = serde_json::to_value(CalendarSource::Ics {}).unwrap();
        assert_eq!(ics, serde_json::json!({"kind": "ics"}));

        let composio = serde_json::to_value(CalendarSource::Composio {
            profile_id: "p1".into(),
            calendar_id: "primary".into(),
        })
        .unwrap();
        assert_eq!(composio["kind"], "composio");
        assert_eq!(composio["profile_id"], "p1");

        // Round-trip through the subscription wrapper, exercising defaults.
        let json = serde_json::json!({"name": "Work", "source": {"kind": "ics"}});
        let sub: CalendarSubscription = serde_json::from_value(json).unwrap();
        assert!(sub.enabled);
        assert!(!sub.id.is_empty());
        assert_eq!(sub.color, "#4f9cf9");
    }

    #[test]
    fn legacy_calendar_profile_migrates_to_disabled_subscription() {
        let mut s = Settings {
            planner_calendar_profile: Some("profile-123".to_string()),
            ..Default::default()
        };

        assert!(s.migrate_legacy_calendar_profile());
        assert!(s.planner_calendar_profile.is_none(), "field must be cleared");
        assert_eq!(s.planner_calendar_subscriptions.len(), 1);
        let sub = &s.planner_calendar_subscriptions[0];
        assert_eq!(sub.name, "Google Calendar");
        assert!(!sub.enabled, "the stub never synced — enabling is explicit");
        assert_eq!(
            sub.source,
            CalendarSource::Composio {
                profile_id: "profile-123".into(),
                calendar_id: "primary".into(),
            }
        );

        // Idempotent: nothing left to migrate.
        assert!(!s.migrate_legacy_calendar_profile());
        assert_eq!(s.planner_calendar_subscriptions.len(), 1);

        // An empty legacy value is cleared without minting a subscription.
        let mut empty = Settings {
            planner_calendar_profile: Some("  ".to_string()),
            ..Default::default()
        };
        assert!(empty.migrate_legacy_calendar_profile());
        assert!(empty.planner_calendar_subscriptions.is_empty());
        assert!(empty.planner_calendar_profile.is_none());
    }

    // ========================================================================
    // Multi-connector ("flavors") tests
    // ========================================================================

    fn test_session() -> crate::session::Session {
        crate::session::Session {
            id: "test-session".to_string(),
            name: "test".to_string(),
            messages: vec![],
            active_context: Default::default(),
            last_updated: chrono::Utc::now(),
            accumulated_cost: 0.0,
            accumulated_tokens: 0,
            accumulated_turns: 0,
            memory_optimization_summary: None,
            composio_profile: None,
            llm_connector_id: None,
            llm_provider: None,
            chat_model: None,
            project_id: None,
            project_tag_user_set: false,
            loaded_skills: HashMap::new(),
            scratchpad: String::new(),
            current_ai_turn_count: 0,
            watch_word_recovery_count: 0,
            scheduled_timers: Vec::new(),
            handoff: None,
        tool_call_history: Vec::new(),
        tab_emoji: None,
        tab_title: None,
        name_user_set: false,
        tab_title_provisional: false,
        history_anchor: None,
        context_ledger: Vec::new(),
        dispatch_link: None,
        dispatched_workers: Vec::new(),
        carried_reads: Vec::new(),
        profile_reach: Vec::new(),
        profile_locked: false,
        allowed_flows: Vec::new(),
        summary_sources: Vec::new(),
        turn_origin: Default::default(),
        }
    }

    #[test]
    fn migrate_creates_instance_for_active_provider() {
        let mut s = Settings::default(); // active_llm = Gemini, all configs default
        assert!(s.migrate_legacy_llm_config());
        assert_eq!(s.llm_connectors.len(), 1);
        assert_eq!(s.llm_connectors[0].provider(), LlmProvider::Gemini);
        assert_eq!(
            s.active_connector_id.as_deref(),
            Some(s.llm_connectors[0].id.as_str())
        );
    }

    #[test]
    fn migrate_includes_configured_legacy_providers() {
        let mut s = Settings::default();
        s.openai_compat_config.endpoint = "http://localhost:11434/v1".to_string();
        s.claude_config.model = "claude-sonnet-4-6".to_string(); // non-default
        assert!(s.migrate_legacy_llm_config());
        let kinds: Vec<LlmProvider> = s.llm_connectors.iter().map(|c| c.provider()).collect();
        assert!(kinds.contains(&LlmProvider::Gemini)); // active provider always migrates
        assert!(kinds.contains(&LlmProvider::OpenAiCompat));
        assert!(kinds.contains(&LlmProvider::Claude));
        // Config payloads carried over
        let oai = s
            .llm_connectors
            .iter()
            .find(|c| c.provider() == LlmProvider::OpenAiCompat)
            .unwrap();
        match &oai.config {
            ProviderInstanceConfig::OpenAiCompat(c) => {
                assert_eq!(c.endpoint, "http://localhost:11434/v1")
            }
            _ => panic!("wrong config variant"),
        }
    }

    #[test]
    fn gemini_4_carbon_is_offered_a_slot_once_on_existing_installs() {
        use crate::llm::config::ProviderInstanceConfig;
        // An install from before Carbon: slots without it, flag absent.
        let mut settings = Settings { gemini_4_carbon_slot_seeded: false, ..Settings::default() };
        let old_slots = |n_empty: usize| {
            let mut v = vec!["gemini-3.7-flash".to_string(), "gemini-2.5-flash".to_string()];
            v.extend(std::iter::repeat_n(String::new(), n_empty));
            v
        };
        settings.gemini_config.model_slots = old_slots(2);
        settings.migrate_legacy_llm_config();
        for c in &mut settings.llm_connectors {
            if let ProviderInstanceConfig::Gemini(g) = &mut c.config {
                g.model_slots = old_slots(2);
            }
        }
        assert!(settings.seed_gemini_4_carbon_slot());
        assert_eq!(settings.gemini_config.model_slots[2], "gemini-4-carbon");
        assert_eq!(settings.gemini_config.model_slots[3], "");
        let gemini: Vec<_> = settings
            .llm_connectors
            .iter()
            .filter_map(|c| match &c.config {
                ProviderInstanceConfig::Gemini(g) => Some(g.model_slots.clone()),
                _ => None,
            })
            .collect();
        assert!(!gemini.is_empty());
        assert!(gemini.iter().all(|s| s[2] == "gemini-4-carbon" && s[..2] == old_slots(0)[..]));

        // Once only: removing it afterwards sticks.
        settings.gemini_config.model_slots[2].clear();
        assert!(!settings.seed_gemini_4_carbon_slot());
        assert_eq!(settings.gemini_config.model_slots[2], "");

        // Already listed, or no empty slot: nothing is added or replaced.
        let mut listed = Settings { gemini_4_carbon_slot_seeded: false, ..Settings::default() };
        let before = listed.gemini_config.model_slots.clone();
        listed.seed_gemini_4_carbon_slot();
        assert_eq!(listed.gemini_config.model_slots, before);
        let mut full = Settings { gemini_4_carbon_slot_seeded: false, ..Settings::default() };
        full.gemini_config.model_slots = vec!["a".to_string(), "b".to_string()];
        full.seed_gemini_4_carbon_slot();
        assert_eq!(full.gemini_config.model_slots, vec!["a".to_string(), "b".to_string()]);

        // A fresh install never needs it; an old settings file does.
        assert!(Settings::default().gemini_4_carbon_slot_seeded);
        let old: Settings = serde_json::from_str("{}").unwrap_or_default();
        let _ = old;
    }

    #[test]
    fn send_to_tabs_defaults_on_for_existing_installs() {
        assert!(Settings::default().hobbes_send_to_tabs);
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("hobbes_send_to_tabs");
        let old: Settings = serde_json::from_value(v).unwrap();
        assert!(old.hobbes_send_to_tabs);
    }

    #[test]
    fn current_tab_title_defaults_on_for_existing_installs() {
        assert!(Settings::default().hobbes_current_tab_title);
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("hobbes_current_tab_title");
        let old: Settings = serde_json::from_value(v).unwrap();
        assert!(old.hobbes_current_tab_title);
    }

    #[test]
    fn gemini_4_hydrogen_and_neon_are_offered_slots_once() {
        let mut settings = Settings { gemini_4_nov_slots_seeded: false, ..Settings::default() };
        settings.gemini_config.model_slots =
            vec!["gemini-3.7-flash".into(), String::new(), "gemini-4-carbon".into(), String::new()];
        assert!(settings.seed_gemini_4_nov_slots());
        assert_eq!(
            settings.gemini_config.model_slots,
            ["gemini-3.7-flash", "gemini-4-hydrogen", "gemini-4-carbon", "gemini-4-neon"]
        );
        // Once only: removing one afterwards sticks.
        settings.gemini_config.model_slots[3].clear();
        assert!(!settings.seed_gemini_4_nov_slots());
        assert_eq!(settings.gemini_config.model_slots[3], "");

        // One empty slot: the first model takes it, nothing is replaced.
        let mut tight = Settings { gemini_4_nov_slots_seeded: false, ..Settings::default() };
        tight.gemini_config.model_slots = vec!["a".into(), String::new()];
        tight.seed_gemini_4_nov_slots();
        assert_eq!(tight.gemini_config.model_slots, ["a", "gemini-4-hydrogen"]);

        assert!(Settings::default().gemini_4_nov_slots_seeded);
    }

    #[test]
    fn gemini_helium_is_offered_a_slot_once() {
        let mut settings = Settings { gemini_helium_slot_seeded: false, ..Settings::default() };
        settings.gemini_config.model_slots = vec!["a".into(), String::new()];
        assert!(settings.seed_gemini_helium_slot());
        assert_eq!(settings.gemini_config.model_slots, ["a", "gemini-helium"]);
        settings.gemini_config.model_slots[1].clear();
        assert!(!settings.seed_gemini_helium_slot());
        assert_eq!(settings.gemini_config.model_slots[1], "");
        assert!(Settings::default().gemini_helium_slot_seeded);
    }

    #[test]
    fn migrate_is_idempotent() {
        let mut s = Settings::default();
        assert!(s.migrate_legacy_llm_config());
        let count = s.llm_connectors.len();
        let active = s.active_connector_id.clone();
        assert!(!s.migrate_legacy_llm_config());
        assert_eq!(s.llm_connectors.len(), count);
        assert_eq!(s.active_connector_id, active);
    }

    #[test]
    fn add_connector_enforces_cap_and_unique_names() {
        let mut s = Settings::default();
        for _ in 0..MAX_LLM_CONNECTORS {
            s.add_connector(
                "Local",
                ProviderInstanceConfig::OpenAiCompat(OpenAiCompatConfig::default()),
            )
            .unwrap();
        }
        assert_eq!(s.llm_connectors.len(), MAX_LLM_CONNECTORS);
        assert!(s
            .add_connector(
                "Local",
                ProviderInstanceConfig::OpenAiCompat(OpenAiCompatConfig::default()),
            )
            .is_err());
        // Unique display names auto-suffixed
        let names: std::collections::HashSet<&str> =
            s.llm_connectors.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.len(), MAX_LLM_CONNECTORS);
        assert!(names.contains("Local"));
        assert!(names.contains("Local 2"));
    }

    #[test]
    fn add_connector_activates_new_instance() {
        let mut s = Settings::default();
        let first = s
            .add_connector("A", ProviderInstanceConfig::Gemini(GeminiConfig::default()))
            .unwrap();
        assert_eq!(s.active_connector_id.as_deref(), Some(first.as_str()));
        let second = s
            .add_connector("B", ProviderInstanceConfig::Claude(ClaudeConfig::default()))
            .unwrap();
        assert_eq!(s.active_connector_id.as_deref(), Some(second.as_str()));
        assert_eq!(s.active_llm, LlmProvider::Claude);
    }

    #[test]
    fn remove_connector_refuses_last_and_reassigns_active() {
        let mut s = Settings::default();
        let a = s
            .add_connector("A", ProviderInstanceConfig::Gemini(GeminiConfig::default()))
            .unwrap();
        assert!(!s.remove_connector(&a), "must refuse removing the last connector");

        let b = s
            .add_connector("B", ProviderInstanceConfig::Claude(ClaudeConfig::default()))
            .unwrap();
        // b is active; removing it reassigns to the first remaining (a)
        assert!(s.remove_connector(&b));
        assert_eq!(s.active_connector_id.as_deref(), Some(a.as_str()));
        assert_eq!(s.active_llm, LlmProvider::Gemini);
        // Unknown id is a no-op... but with one left it refuses anyway
        assert!(!s.remove_connector("nonexistent"));
    }

    #[test]
    fn rename_connector_keeps_names_unique() {
        let mut s = Settings::default();
        let a = s
            .add_connector("A", ProviderInstanceConfig::Gemini(GeminiConfig::default()))
            .unwrap();
        let b = s
            .add_connector("B", ProviderInstanceConfig::Gemini(GeminiConfig::default()))
            .unwrap();
        s.rename_connector(&b, "A"); // collides — ignored
        assert_eq!(s.connector_by_id(&b).unwrap().name, "B");
        s.rename_connector(&a, "Primary");
        assert_eq!(s.connector_by_id(&a).unwrap().name, "Primary");
        s.rename_connector(&b, "   "); // blank — ignored
        assert_eq!(s.connector_by_id(&b).unwrap().name, "B");
    }

    #[test]
    fn connector_for_session_fallback_chain() {
        let mut s = Settings::default();
        let gemini_id = s
            .add_connector("G", ProviderInstanceConfig::Gemini(GeminiConfig::default()))
            .unwrap();
        let claude_id = s
            .add_connector("C", ProviderInstanceConfig::Claude(ClaudeConfig::default()))
            .unwrap();
        // active is claude_id (last added)

        // 1. Pinned connector id wins
        let mut session = test_session();
        session.llm_connector_id = Some(gemini_id.clone());
        session.llm_provider = Some(LlmProvider::Gemini);
        assert_eq!(s.connector_for_session(&session).unwrap().id, gemini_id);

        // 2. Legacy session (kind only) → first connector of that kind
        let mut legacy = test_session();
        legacy.llm_provider = Some(LlmProvider::Gemini);
        assert_eq!(s.connector_for_session(&legacy).unwrap().id, gemini_id);

        // 3. Stale pinned id → kind match fallback
        let mut stale = test_session();
        stale.llm_connector_id = Some("deleted-id".to_string());
        stale.llm_provider = Some(LlmProvider::Claude);
        assert_eq!(s.connector_for_session(&stale).unwrap().id, claude_id);

        // 4. No pins at all → global active connector
        let unpinned = test_session();
        assert_eq!(s.connector_for_session(&unpinned).unwrap().id, claude_id);

        // 5. No connectors configured → None
        let empty = Settings::default();
        assert!(empty.connector_for_session(&unpinned).is_none());
    }

    #[test]
    fn chat_model_for_session_resolves_through_connector() {
        let mut s = Settings::default();
        let mut oai = OpenAiCompatConfig::default();
        oai.endpoint = "http://a:8000/v1".to_string();
        oai.model = "qwen-3.6".to_string();
        let oai_id = s
            .add_connector("Local A", ProviderInstanceConfig::OpenAiCompat(oai))
            .unwrap();

        let mut session = test_session();
        session.llm_connector_id = Some(oai_id);
        // No session model override → connector's configured model
        assert_eq!(s.chat_model_for_session(&session), "qwen-3.6");
        // Session override wins
        session.chat_model = Some("other-model".to_string());
        assert_eq!(s.chat_model_for_session(&session), "other-model");
    }

    #[test]
    fn two_instances_of_same_kind_keep_separate_configs() {
        let mut s = Settings::default();
        let mut a = OpenAiCompatConfig::default();
        a.endpoint = "http://a:8000/v1".to_string();
        a.max_context_tokens = Some(32_000);
        a.watch_words_enabled = true;
        let mut b = OpenAiCompatConfig::default();
        b.endpoint = "http://b:8000/v1".to_string();
        b.max_context_tokens = Some(8_000);
        let a_id = s
            .add_connector("A", ProviderInstanceConfig::OpenAiCompat(a))
            .unwrap();
        let b_id = s
            .add_connector("B", ProviderInstanceConfig::OpenAiCompat(b))
            .unwrap();

        let inst_a = s.connector_by_id(&a_id).unwrap();
        let inst_b = s.connector_by_id(&b_id).unwrap();
        assert_eq!(
            s.resolve_context_window_for_connector(inst_a, "some-model"),
            Some(32_000)
        );
        assert_eq!(
            s.resolve_context_window_for_connector(inst_b, "some-model"),
            Some(8_000)
        );
        match (&inst_a.config, &inst_b.config) {
            (
                ProviderInstanceConfig::OpenAiCompat(ca),
                ProviderInstanceConfig::OpenAiCompat(cb),
            ) => {
                assert!(ca.watch_words_enabled);
                assert!(!cb.watch_words_enabled);
            }
            _ => panic!("wrong config variants"),
        }
    }

    #[test]
    fn settings_json_roundtrip_preserves_connectors_but_not_keys() {
        let mut s = Settings::default();
        let mut cfg = GeminiConfig::default();
        cfg.api_key = Some("secret".to_string());
        let id = s
            .add_connector("My Gemini", ProviderInstanceConfig::Gemini(cfg))
            .unwrap();

        let json = serde_json::to_string(&s).unwrap();
        assert!(
            !json.contains("secret"),
            "api keys must never serialize into settings.json"
        );
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.llm_connectors.len(), 1);
        let inst = restored.connector_by_id(&id).unwrap();
        assert_eq!(inst.name, "My Gemini");
        assert_eq!(inst.provider(), LlmProvider::Gemini);
        assert!(inst.config.api_key().is_none());
        assert_eq!(restored.active_connector_id.as_deref(), Some(id.as_str()));
    }

    #[test]
    fn session_deserializes_without_connector_id() {
        // Old sessions.db rows have llm_provider but no llm_connector_id
        let mut session = test_session();
        session.llm_provider = Some(LlmProvider::Claude);
        let mut value = serde_json::to_value(&session).unwrap();
        value.as_object_mut().unwrap().remove("llm_connector_id");
        let restored: crate::session::Session = serde_json::from_value(value).unwrap();
        assert_eq!(restored.llm_connector_id, None);
        assert_eq!(restored.llm_provider, Some(LlmProvider::Claude));
    }

    #[test]
    fn hotkey_settings_default_has_fleet_toggle() {
        assert!(!HotkeySettings::default().toggle_fleet.is_empty());
    }

    #[test]
    fn hotkey_settings_legacy_json_without_fleet_field_uses_default() {
        // A hotkeys blob persisted before `toggle_fleet` existed must still
        // deserialize, falling back to the default combo.
        let legacy = serde_json::json!({
            "toggle_settings": "CmdOrCtrl+,",
            "toggle_history": "CmdOrCtrl+Shift+H",
            "toggle_mcp": "CmdOrCtrl+Shift+M",
            "toggle_planner": "CmdOrCtrl+Shift+T",
            "toggle_profile": "CmdOrCtrl+Shift+P",
            "toggle_provider": "CmdOrCtrl+Shift+L",
            "toggle_attachments": "CmdOrCtrl+Shift+A",
            "toggle_tray": "CmdOrCtrl+Shift+Space",
            "toggle_new_chat": "CmdOrCtrl+Shift+N",
            "toggle_new_chat_with_memory": "CmdOrCtrl+Alt+N",
            "toggle_scroll_to_bottom": "CmdOrCtrl+Shift+ArrowDown",
            "toggle_focus_chat": "CmdOrCtrl+/",
            "submit_chat": "CmdOrCtrl+Enter",
            "cancel_generation": "CmdOrCtrl+.",
            "switch_tab_1": "CmdOrCtrl+Shift+1",
            "switch_tab_2": "CmdOrCtrl+Shift+2",
            "switch_tab_3": "CmdOrCtrl+Shift+3",
            "switch_tab_4": "CmdOrCtrl+Shift+4",
            "switch_tab_5": "CmdOrCtrl+Shift+5",
            "switch_tab_6": "CmdOrCtrl+Shift+6",
            "switch_tab_7": "CmdOrCtrl+Shift+7",
            "switch_tab_8": "CmdOrCtrl+Shift+8",
            "switch_tab_9": "CmdOrCtrl+Shift+9",
        });
        let restored: HotkeySettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(restored.toggle_fleet, default_toggle_fleet());
        assert_eq!(restored.quick_capture, "CmdOrCtrl+K");
        assert_eq!(restored.interrupt_turn, "Escape");
        assert_eq!(restored.history_search, "Control+R");
    }
}

/// Test fixture for delegation model choice: a configured Claude connector
/// (default slots: Opus 5.5, Sonnet 5.5, Haiku 5.5, Fable 5.1; summary
/// Haiku 5.5), a configured local OpenAI-compatible one ("qwen-3.6", no
/// slots), and an unconfigured one (no endpoint). Claude is the global
/// active connector.
#[cfg(test)]
pub(crate) fn test_delegation_settings() -> Settings {
    let mut s = Settings::default();
    let local = OpenAiCompatConfig {
        endpoint: "http://localhost:8000/v1".to_string(),
        model: "qwen-3.6".to_string(),
        ..Default::default()
    };
    s.add_connector("Local", ProviderInstanceConfig::OpenAiCompat(local)).unwrap();
    s.add_connector("Unset", ProviderInstanceConfig::OpenAiCompat(OpenAiCompatConfig::default()))
        .unwrap();
    let claude = ClaudeConfig { api_key: Some("test-key".to_string()), ..Default::default() };
    s.add_connector("Claude", ProviderInstanceConfig::Claude(claude)).unwrap();
    s
}

#[cfg(test)]
mod allowed_model_tests {
    use super::*;

    fn pairs(s: &Settings) -> Vec<(String, String)> {
        s.allowed_models().into_iter().map(|a| (a.connector_name, a.model)).collect()
    }

    #[test]
    fn allowed_list_is_slots_plus_active_and_summary_sorted_and_stable() {
        let s = test_delegation_settings();
        let p = pairs(&s);
        let expect: Vec<(String, String)> = [
            ("Claude", "claude-fable-5-2"),
            ("Claude", "claude-haiku-5-5"),
            ("Claude", "claude-opus-5-5"),
            ("Claude", "claude-opus-5-6"),
            ("Claude", "claude-sonnet-5-6"),
            ("Local", "qwen-3.6"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(p, expect, "unconfigured connectors and empty slots are left out");

        // Connector order in settings doesn't matter: the list is sorted.
        let mut reordered = s.clone();
        reordered.llm_connectors.reverse();
        assert_eq!(pairs(&reordered), expect);
        // Same input, same output.
        assert_eq!(s.allowed_models(), s.allowed_models());
        assert_eq!(
            allowed_models_listing(&s.allowed_models()),
            "Claude: claude-fable-5-2, claude-haiku-5-5, claude-opus-5-5, claude-opus-5-6, claude-sonnet-5-6; \
             Local: qwen-3.6"
        );
    }

    #[test]
    fn model_choice_validates_against_the_allowed_list() {
        let s = test_delegation_settings();
        assert_eq!(s.resolve_model_choice(None, None).unwrap(), None);

        let c = s.resolve_model_choice(Some("claude"), Some("claude-haiku-5-5")).unwrap().unwrap();
        assert_eq!(c.connector_name, "Claude");
        assert_eq!(c.provider, LlmProvider::Claude);
        assert_eq!(c.model.as_deref(), Some("claude-haiku-5-5"));

        // Model only: found on the connector offering it.
        let c = s.resolve_model_choice(None, Some("qwen-3.6")).unwrap().unwrap();
        assert_eq!(c.connector_name, "Local");
        // Connector only (by id): its own active model.
        let local_id = s.llm_connectors.iter().find(|c| c.name == "Local").unwrap().id.clone();
        let c = s.resolve_model_choice(Some(&local_id), None).unwrap().unwrap();
        assert_eq!((c.connector_id.as_str(), c.model.as_deref()), (local_id.as_str(), None));

        // Errors list what is allowed; never a silent fallback.
        let e = s.resolve_model_choice(None, Some("gpt-9")).unwrap_err();
        assert!(e.contains("gpt-9") && e.contains("Claude: claude-fable-5-2"), "{e}");
        let e = s.resolve_model_choice(Some("Bedrock"), Some("claude-haiku-5-5")).unwrap_err();
        assert!(e.contains("unknown connector 'Bedrock'") && e.contains("allowed:"), "{e}");
        let e = s.resolve_model_choice(Some("Local"), Some("claude-haiku-5-5")).unwrap_err();
        assert!(e.contains("isn't available on connector 'Local'"), "{e}");
        let e = s.resolve_model_choice(Some("Unset"), None).unwrap_err();
        assert!(e.contains("isn't configured"), "{e}");
    }

    #[test]
    fn short_labels_read_like_names() {
        assert_eq!(short_model_label("claude-haiku-5-5"), "Haiku 5.5");
        assert_eq!(short_model_label("gemini-3.7-flash"), "Gemini 3.7 Flash");
        assert_eq!(short_model_label("qwen-3.6"), "qwen-3.6");
        assert_eq!(short_model_label("sonnet"), "sonnet");
    }
}
