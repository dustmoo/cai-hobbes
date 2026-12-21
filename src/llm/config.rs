use super::claude_models::ClaudeModel;
use super::gemini::GeminiModel;
use serde::{Deserialize, Serialize};

/// Minimum context window (in tokens) below which Hobbes — a tool-calling
/// harness — is prone to degraded behavior. The system prompt plus MCP tool
/// definitions alone routinely consume ~5–7K tokens, so a smaller window
/// leaves little room for tool results; the model then loops, re-requesting
/// data that has been truncated out of its context. Surfaced as a warning at
/// connector set-time (Settings) and as a banner in chat.
pub const RECOMMENDED_MIN_CONTEXT_TOKENS: usize = 16_384;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GeminiConfig {
    #[serde(skip)]
    pub api_key: Option<String>,
    pub chat_model: String,
    pub summary_model: String,
    #[serde(default)]
    pub thinking_enabled: bool,
    #[serde(default = "default_thinking_level")]
    pub thinking_level: String,
    #[serde(default)]
    pub thinking_budget: Option<i32>,
    #[serde(default = "default_model_slots")]
    pub model_slots: Vec<String>,
    /// Per-provider context tuning overrides (None = use global defaults)
    #[serde(default)]
    pub context_tuning: ContextTuningPreset,
    #[serde(default)]
    pub context_caching_enabled: bool,
    #[serde(default = "default_cache_ttl")]
    pub cache_ttl_seconds: u32,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            // Fast general-purpose frontier model, on both Free and Paid tiers
            chat_model: GeminiModel::Gemini4Hydrogen.canonical_slug().to_string(),
            summary_model: GeminiModel::Gemini3_8Flash.canonical_slug().to_string(),
            thinking_enabled: false,
            thinking_level: default_thinking_level(),
            thinking_budget: None,
            model_slots: default_model_slots(),
            context_tuning: ContextTuningPreset::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: default_cache_ttl(),
        }
    }
}

pub fn default_thinking_level() -> String {
    "high".to_string()
}

pub fn default_cache_ttl() -> u32 {
    300
}

pub fn default_model_slots() -> Vec<String> {
    use GeminiModel::*;
    // Slot 0 is the default chat model. Models with a free tier come first;
    // the paid-only Gemini 4 models follow.
    let mut slots: Vec<String> = [
        Gemini4Hydrogen,
        Gemini3_8Flash,
        Gemini3_6Flash,
        Gemini3_5FlashLite,
        Gemini3_1ProPreview,
        Gemini4Argon,
        Gemini4Carbon,
        Gemini4Neon,
        GeminiHelium,
    ]
    .iter()
    .map(|m| m.canonical_slug().to_string())
    .collect();
    slots.resize(10, String::new());
    slots
}

fn default_empty_model_slots() -> Vec<String> {
    vec!["".to_string(); 10]
}

/// Default Claude quick-switch slots: current models first, remaining slots
/// empty. Slot 0 mirrors `ClaudeModel::DEFAULT_CHAT_SLUG` rather than naming
/// a model directly, so the two can't drift out of sync the way they did
/// when the Claude 5 family shipped and this stayed pinned to the old 4.x
/// flagship (`claude-opus-4-8`) after `DEFAULT_CHAT_SLUG` moved on.
pub fn default_claude_model_slots() -> Vec<String> {
    let mut slots: Vec<String> = vec![
        ClaudeModel::DEFAULT_CHAT_SLUG.to_string(),
        ClaudeModel::Opus5_6.canonical_slug().to_string(),
        ClaudeModel::Sonnet5_6.canonical_slug().to_string(),
        ClaudeModel::Haiku5_5.canonical_slug().to_string(),
        ClaudeModel::Fable5_2.canonical_slug().to_string(),
    ];
    slots.resize(10, String::new());
    slots
}

/// Default max output tokens for Claude requests. Anthropic requires an explicit
/// `max_tokens`; this streaming-safe default works across all current models and
/// is user-editable in settings.
pub fn default_claude_max_tokens() -> Option<u32> {
    Some(32_000)
}


/// Per-provider overrides for context tuning.
/// All fields are Option — None means "use global Settings default".
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ContextTuningPreset {
    pub chat_history_length: Option<usize>,
    pub max_tool_output_length: Option<usize>,
    pub max_active_tool_output_length: Option<usize>,
    pub max_summary_chars: Option<usize>,
    pub max_entity_count: Option<usize>,
    /// Convert tool results from JSON to compact markdown for smaller models.
    /// None = use provider default (true for OpenAI-compat, false for others).
    pub compact_tool_results: Option<bool>,
    /// Fraction of the context window to allocate for active tool results (0.0–1.0).
    /// None = use global default (0.30 = 30%).
    pub tool_result_budget_ratio: Option<f64>,
    /// Characters per token ratio for context budget calculations.
    /// English prose ≈ 4.0, CJK/code-heavy content ≈ 2.0.
    /// None = use global default (3.0).
    pub chars_per_token: Option<f64>,
    /// Fraction of remaining context allocated to the currently active tool result
    pub active_result_budget_ratio: Option<f64>,
    /// Reserved fraction of context window to prevent overflow
    pub context_safety_margin: Option<f64>,
    /// Maximum fraction of context window for system instructions
    pub system_prompt_budget_ratio: Option<f64>,
}

impl ContextTuningPreset {
    /// Clamp a budget ratio to the valid 5–95% range.
    /// Centralizes the magic numbers used in prompt_builder and settings_panel.
    pub fn clamp_budget_ratio(ratio: f64) -> f64 {
        ratio.clamp(0.05, 0.95)
    }
}
/// A watch word pattern that triggers automatic continuation when detected
/// in the model's output. Useful for models that stall mid-sentence
/// (e.g., Qwen 3.6 halts after "Let me ...").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchWord {
    /// The pattern to match (case-insensitive). Matched via `contains`
    /// against the model's final text output.
    pub pattern: String,
    /// Custom instruction to inject as a user message when this watch word
    /// fires. If empty, a default continuation instruction is used.
    #[serde(default)]
    pub instruction: String,
}

impl WatchWord {
    /// Check whether `text` contains this watch word (case-insensitive).
    pub fn matches(&self, text: &str) -> bool {
        if self.pattern.is_empty() {
            return false;
        }
        text.to_lowercase().contains(&self.pattern.to_lowercase())
    }

    /// Return the instruction to inject, falling back to a sensible default.
    pub fn effective_instruction(&self) -> &str {
        if self.instruction.trim().is_empty() {
            "You stopped mid-response without completing the action you described. Do NOT repeat what you already said — proceed directly with the actual tool call or action you were about to perform."
        } else {
            &self.instruction
        }
    }
}

/// Default watch words shipped with Hobbes — covers the most common stall
/// patterns observed with Qwen and similar models.
pub fn default_watch_words() -> Vec<WatchWord> {
    vec![WatchWord {
        pattern: "Let me ".to_string(),
        instruction: String::new(), // Uses the default effective_instruction
    }]
}

/// Default maximum number of watch-word-triggered recoveries per user turn.
/// Resets when the user sends a new message.
pub fn default_max_watch_word_recoveries() -> u32 {
    3
}

/// Default max response length (in characters) for watch word detection.
/// Responses longer than this are assumed complete and skip watch word checks.
pub fn default_watch_word_max_response_chars() -> usize {
    500
}

/// Which OpenAI API surface to target. The newest OpenAI reasoning models
/// (gpt-5 / o-series) are served only by the Responses API; everything else
/// (local servers, OpenRouter, older OpenAI models) uses Chat Completions.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApiStyle {
    /// Use the Responses API for OpenAI's gpt-5/o-series on api.openai.com;
    /// Chat Completions everywhere else.
    #[default]
    Auto,
    /// Always use Chat Completions (`/v1/chat/completions`).
    ChatCompletions,
    /// Always use the Responses API (`/v1/responses`).
    Responses,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenAiCompatConfig {
    pub endpoint: String, // "http://localhost:11434/v1"
    pub model: String,    // "llama3.2"
    /// Which OpenAI API surface to target (Auto routes by endpoint + model).
    #[serde(default)]
    pub api_style: ApiStyle,
    #[serde(skip)]
    pub api_key: Option<String>, // Optional for local providers
    pub summary_model: Option<String>, // Falls back to model
    #[serde(default = "default_empty_model_slots")]
    pub model_slots: Vec<String>, // Provider-scoped quick-switch slots
    /// Enable sending tool/function definitions to the provider.
    /// Most local servers (vLLM, Ollama, llama.cpp) require special flags
    /// (e.g. --enable-auto-tool-choice) or don't support tools at all.
    /// Default: false — tools are NOT sent unless explicitly opted in.
    #[serde(default)]
    pub tools_enabled: bool,

    /// Enable thinking/reasoning mode for models that support it (e.g. Gemma 4, Qwen3).
    /// When enabled, sends `chat_template_kwargs: {"enable_thinking": true}` to vLLM
    /// so the server activates the reasoning parser and separates thinking from response.
    /// Default: false.
    #[serde(default)]
    pub thinking_enabled: bool,

    /// Reasoning effort for OpenAI reasoning models (`low` … `max`). Empty
    /// means the request names none and the model's own default applies.
    /// Sent only when the model accepts the value, see
    /// `openai_responses::reasoning_efforts`.
    #[serde(default)]
    pub reasoning_effort: String,

    /// Maximum context window in tokens. Auto-populated from model discovery
    /// (vLLM's max_model_len, Ollama's num_ctx). User-overridable in settings.
    /// None = no enforcement (backwards-compatible, safe for Gemini's 1M+ context).
    #[serde(default)]
    pub max_context_tokens: Option<usize>,
    /// Per-provider context tuning overrides (None = use global defaults)
    #[serde(default)]
    pub context_tuning: ContextTuningPreset,

    /// Master toggle for watch word auto-recovery.
    /// When enabled, the harness scans completed AI responses for stall
    /// patterns and automatically triggers a continuation turn.
    #[serde(default)]
    pub watch_words_enabled: bool,

    /// Watch word patterns that trigger auto-recovery when detected in output.
    #[serde(default = "default_watch_words")]
    pub watch_words: Vec<WatchWord>,

    /// Maximum number of watch-word-triggered recoveries allowed per user
    /// turn before halting. Prevents infinite loops if the model keeps
    /// producing stalled output. Resets when the user sends a new message.
    #[serde(default = "default_max_watch_word_recoveries")]
    pub max_watch_word_recoveries: u32,

    /// Watch words are only checked when the AI's response is shorter than
    /// this character count. Long responses are almost certainly complete
    /// even if they happen to contain a watch word pattern. This prevents
    /// false positives on legitimate text like "Let me summarize...".
    /// Default: 500 characters.
    #[serde(default = "default_watch_word_max_response_chars")]
    pub watch_word_max_response_chars: usize,
}

impl Default for OpenAiCompatConfig {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            model: String::new(),
            api_style: ApiStyle::default(),
            api_key: None,
            summary_model: None,
            model_slots: default_empty_model_slots(),
            tools_enabled: false,
            thinking_enabled: false,
            reasoning_effort: String::new(),
            max_context_tokens: None,
            context_tuning: ContextTuningPreset::default(),
            watch_words_enabled: false,
            watch_words: default_watch_words(),
            max_watch_word_recoveries: default_max_watch_word_recoveries(),
            watch_word_max_response_chars: default_watch_word_max_response_chars(),
        }
    }
}

/// How long Anthropic keeps a prompt-cache entry alive after its last read.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeCacheTtl {
    /// 5 minutes (default). Cache writes bill at 1.25x the input price.
    #[default]
    FiveMinutes,
    /// 1 hour. Cache writes bill at 2x the input price.
    OneHour,
}

fn default_true() -> bool {
    true
}

pub fn default_keepalive_max_idle_minutes() -> u32 {
    30
}

pub fn default_keepalive_daily_cap_usd() -> f64 {
    1.0
}

pub fn default_keepalive_min_prefix_tokens() -> u32 {
    8_000
}

/// 4m15s: fires well inside the 5-minute TTL even with timer and clock
/// jitter (the TTL counts from the start of the previous request).
pub fn default_keepalive_refresh_secs() -> u32 {
    255
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClaudeConfig {
    #[serde(skip)]
    pub api_key: Option<String>,
    pub model: String, // canonical Anthropic alias, e.g. "claude-opus-4-8"
    pub summary_model: Option<String>,
    #[serde(default = "default_claude_max_tokens")]
    pub max_tokens: Option<u32>, // Claude requires explicit max_tokens
    #[serde(default)]
    pub extended_thinking: bool,
    /// Thinking level (`output_config.effort`: `low` … `max`). Empty means
    /// the request names none and the model's own default applies. Sent only
    /// when the model accepts the value (`ClaudeModel::effort_for`).
    #[serde(default)]
    pub effort: String,
    /// Anthropic prompt caching (`cache_control` markers). On by default,
    /// including for settings.json files written before the field existed.
    #[serde(default = "default_true")]
    pub prompt_caching_enabled: bool,
    #[serde(default)]
    pub cache_ttl: ClaudeCacheTtl,
    /// Debug flag (settings.json only, no UI): opt into Anthropic's cache
    /// diagnostics beta so the API names where a cache miss diverged.
    #[serde(default)]
    pub cache_diagnostics: bool,
    /// Keep an idle tab's 5-minute cache entry alive with cheap
    /// `max_tokens: 0` refresh requests (see `llm::claude::keepalive`).
    #[serde(default = "default_true")]
    pub keepalive_enabled: bool,
    /// Stop refreshing once the tab has been idle this long.
    #[serde(default = "default_keepalive_max_idle_minutes")]
    pub keepalive_max_idle_minutes: u32,
    /// Daily ceiling on keep-alive spend (USD, local day, all tabs).
    #[serde(default = "default_keepalive_daily_cap_usd")]
    pub keepalive_daily_cap_usd: f64,
    /// Cached prefixes smaller than this aren't worth refreshing
    /// (settings.json only, no UI).
    #[serde(default = "default_keepalive_min_prefix_tokens")]
    pub keepalive_min_prefix_tokens: u32,
    /// Seconds after a request starts before it is refreshed. Clamped below
    /// the 5-minute TTL (settings.json only, no UI).
    #[serde(default = "default_keepalive_refresh_secs")]
    pub keepalive_refresh_secs: u32,
    #[serde(default = "default_claude_model_slots")]
    pub model_slots: Vec<String>, // Provider-scoped quick-switch slots
    /// Per-provider context tuning overrides (None = use global defaults)
    #[serde(default)]
    pub context_tuning: ContextTuningPreset,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            model: ClaudeModel::DEFAULT_CHAT_SLUG.to_string(),
            // Default summaries to a cheaper model; falls back to `model` if unset.
            summary_model: Some(ClaudeModel::Haiku5_5.canonical_slug().to_string()),
            max_tokens: default_claude_max_tokens(),
            extended_thinking: false,
            effort: String::new(),
            prompt_caching_enabled: true,
            cache_ttl: ClaudeCacheTtl::default(),
            cache_diagnostics: false,
            keepalive_enabled: true,
            keepalive_max_idle_minutes: default_keepalive_max_idle_minutes(),
            keepalive_daily_cap_usd: default_keepalive_daily_cap_usd(),
            keepalive_min_prefix_tokens: default_keepalive_min_prefix_tokens(),
            keepalive_refresh_secs: default_keepalive_refresh_secs(),
            model_slots: default_claude_model_slots(),
            context_tuning: ContextTuningPreset::default(),
        }
    }
}

/// Provider-kind-tagged config payload for a named connector instance.
/// Wraps the existing per-provider config structs; their `#[serde(skip)]`
/// api_key fields carry through, so keys never land in settings.json.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProviderInstanceConfig {
    Gemini(GeminiConfig),
    OpenAiCompat(OpenAiCompatConfig),
    Claude(ClaudeConfig),
}

impl ProviderInstanceConfig {
    /// The provider kind of this config.
    pub fn provider(&self) -> crate::settings::LlmProvider {
        match self {
            Self::Gemini(_) => crate::settings::LlmProvider::Gemini,
            Self::OpenAiCompat(_) => crate::settings::LlmProvider::OpenAiCompat,
            Self::Claude(_) => crate::settings::LlmProvider::Claude,
        }
    }

    /// A default config of the given kind (used when adding a new connector).
    pub fn default_for(provider: crate::settings::LlmProvider) -> Self {
        match provider {
            crate::settings::LlmProvider::Gemini => Self::Gemini(GeminiConfig::default()),
            crate::settings::LlmProvider::OpenAiCompat => {
                Self::OpenAiCompat(OpenAiCompatConfig::default())
            }
            crate::settings::LlmProvider::Claude => Self::Claude(ClaudeConfig::default()),
        }
    }

    pub fn chat_model(&self) -> String {
        match self {
            Self::Gemini(c) => c.chat_model.clone(),
            Self::OpenAiCompat(c) => c.model.clone(),
            Self::Claude(c) => c.model.clone(),
        }
    }

    pub fn model_slots(&self) -> &Vec<String> {
        match self {
            Self::Gemini(c) => &c.model_slots,
            Self::OpenAiCompat(c) => &c.model_slots,
            Self::Claude(c) => &c.model_slots,
        }
    }

    pub fn context_tuning(&self) -> &ContextTuningPreset {
        match self {
            Self::Gemini(c) => &c.context_tuning,
            Self::OpenAiCompat(c) => &c.context_tuning,
            Self::Claude(c) => &c.context_tuning,
        }
    }

    pub fn api_key(&self) -> Option<&String> {
        match self {
            Self::Gemini(c) => c.api_key.as_ref(),
            Self::OpenAiCompat(c) => c.api_key.as_ref(),
            Self::Claude(c) => c.api_key.as_ref(),
        }
    }

    pub fn set_api_key(&mut self, key: Option<String>) {
        match self {
            Self::Gemini(c) => c.api_key = key,
            Self::OpenAiCompat(c) => c.api_key = key,
            Self::Claude(c) => c.api_key = key,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_model_slots_has_gemini_slugs() {
        let slots = default_model_slots();
        assert_eq!(slots.len(), 10);
        // First 9 should be non-empty Gemini slugs, default chat model first
        assert_eq!(slots[0], "gemini-4-hydrogen");
        assert_eq!(slots[0], GeminiConfig::default().chat_model);
        for i in 0..9 {
            assert!(slots[i].contains("gemini"), "Slot {} should be a Gemini model", i);
        }
        assert_eq!(slots[1], "gemini-3.8-flash");
        assert_eq!(
            slots[5..9],
            ["gemini-4-argon", "gemini-4-carbon", "gemini-4-neon", "gemini-helium"]
        );
        // Nothing Google has shut down or deprecated is offered by default.
        for gone in ["gemini-3.7-flash", "gemini-3.5-flash", "gemini-2.5-flash"] {
            assert!(!slots.iter().any(|s| s == gone), "{gone} should not be a default slot");
        }
        // Last slot should be empty
        for i in 9..10 {
            assert!(slots[i].is_empty(), "Slot {} should be empty", i);
        }
    }

    #[test]
    fn test_empty_model_slots_for_openai_and_claude() {
        let slots = default_empty_model_slots();
        assert_eq!(slots.len(), 10);
        for (i, slot) in slots.iter().enumerate() {
            assert!(slot.is_empty(), "Slot {} should be empty for non-Gemini providers", i);
        }
    }

    #[test]
    fn test_gemini_config_defaults() {
        let config = GeminiConfig::default();
        assert_eq!(config.chat_model, "gemini-4-hydrogen");
        assert_eq!(config.summary_model, "gemini-3.8-flash");
        assert!(!config.thinking_enabled);
        assert_eq!(config.thinking_level, "high");
        assert!(config.api_key.is_none());
    }

    #[test]
    fn test_openai_compat_config_starts_with_empty_slots() {
        let config = OpenAiCompatConfig::default();
        for (i, slot) in config.model_slots.iter().enumerate() {
            assert!(slot.is_empty(), "OpenAI-compat slot {} should be empty by default", i);
        }
    }

    #[test]
    fn test_claude_config_defaults() {
        let config = ClaudeConfig::default();
        assert_eq!(config.model_slots.len(), 10);
        // First slots are pre-filled with current Claude models.
        assert_eq!(config.model_slots[0], "claude-opus-5-5");
        assert_eq!(
            config.model_slots[1..5],
            ["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5", "claude-fable-5-2"]
        );
        // Trailing slots remain empty.
        for i in 5..10 {
            assert!(config.model_slots[i].is_empty(), "Claude slot {} should be empty", i);
        }
        // Sensible non-empty default model + required max_tokens.
        assert_eq!(config.model, "claude-opus-5-5");
        assert!(config.max_tokens.is_some());
    }

    #[test]
    fn test_watch_word_matches_case_insensitive() {
        let ww = WatchWord {
            pattern: "Let me ".to_string(),
            instruction: String::new(),
        };
        assert!(ww.matches("Let me check that for you"));
        assert!(ww.matches("let me check that for you"));
        assert!(ww.matches("OK, LET ME check that"));
        assert!(!ww.matches("I'll let you know"));
    }

    #[test]
    fn test_watch_word_contains_not_ends_with() {
        let ww = WatchWord {
            pattern: "Let me ".to_string(),
            instruction: String::new(),
        };
        // Pattern appears in the middle — should match
        assert!(ww.matches("I will now... Let me think about this for a moment."));
        // Pattern at the end
        assert!(ww.matches("Let me "));
    }

    #[test]
    fn test_watch_word_empty_pattern_never_matches() {
        let ww = WatchWord {
            pattern: String::new(),
            instruction: String::new(),
        };
        assert!(!ww.matches("anything at all"));
        assert!(!ww.matches(""));
    }

    #[test]
    fn test_watch_word_effective_instruction_default() {
        let ww = WatchWord {
            pattern: "test".to_string(),
            instruction: String::new(),
        };
        assert!(ww.effective_instruction().contains("stopped mid-response"));
    }

    #[test]
    fn test_watch_word_effective_instruction_custom() {
        let ww = WatchWord {
            pattern: "test".to_string(),
            instruction: "Custom recovery instruction".to_string(),
        };
        assert_eq!(ww.effective_instruction(), "Custom recovery instruction");
    }

    #[test]
    fn test_default_watch_words_not_empty() {
        let words = default_watch_words();
        assert!(!words.is_empty(), "Should ship with at least one default watch word");
        assert!(words[0].matches("Let me check that"));
    }

    #[test]
    fn test_openai_compat_default_watch_words() {
        let config = OpenAiCompatConfig::default();
        assert!(!config.watch_words_enabled, "Watch words should be disabled by default");
        assert!(!config.watch_words.is_empty(), "Should have default watch words pre-populated");
        assert_eq!(config.max_watch_word_recoveries, 3);
    }

    #[test]
    fn test_watch_word_serialization_roundtrip() {
        let ww = WatchWord {
            pattern: "Let me ".to_string(),
            instruction: "Continue please".to_string(),
        };
        let json = serde_json::to_string(&ww).unwrap();
        let deserialized: WatchWord = serde_json::from_str(&json).unwrap();
        assert_eq!(ww, deserialized);
    }
}
