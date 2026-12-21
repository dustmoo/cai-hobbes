use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::Mutex;

use super::types::LlmPrompt;
use super::GeminiConfig;
use super::LlmConnector;
use crate::components::shared::{StreamMessage, ToolCall, UsageData};
use crate::mcp::manager::McpContext;

use crate::session::Tool;

/// Header the Gemini API reads the key from. Sent as a header rather than a
/// `?key=` query param so the key never lands in a URL — reqwest echoes URLs
/// in its error `Display`, and those errors get logged.
pub(crate) const GEMINI_API_KEY_HEADER: &str = "x-goog-api-key";

/// Attach the Gemini API key to a request as a sensitive header (redacted
/// from reqwest's `Debug` output).
pub(crate) fn with_gemini_key(rb: reqwest::RequestBuilder, api_key: &str) -> reqwest::RequestBuilder {
    match reqwest::header::HeaderValue::from_str(api_key) {
        Ok(mut v) => {
            v.set_sensitive(true);
            rb.header(GEMINI_API_KEY_HEADER, v)
        }
        // Invalid header bytes: let reqwest surface the error at send time.
        Err(_) => rb.header(GEMINI_API_KEY_HEADER, api_key),
    }
}

/// Boxed, URL-free form of a reqwest error.
fn boxed_net_err(e: reqwest::Error) -> Box<dyn std::error::Error + Send + Sync> {
    crate::log_utils::net_err(e).into()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_thoughts: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_config: Option<ThinkingConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_schema: Option<serde_json::Value>,
}

impl GenerationConfig {
    /// A generation config carrying only a thinking config, or `None` when
    /// there is no thinking config to send.
    fn with_thinking(thinking_config: Option<ThinkingConfig>) -> Option<Self> {
        thinking_config.map(|tc| GenerationConfig {
            thinking_config: Some(tc),
            response_mime_type: None,
            response_schema: None,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GeminiRequest {
    pub contents: Vec<Content>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Tool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_instruction: Option<SystemInstruction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_config: Option<ToolConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation_config: Option<GenerationConfig>,
    #[serde(rename = "cachedContent", skip_serializing_if = "Option::is_none")]
    pub cached_content: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ToolConfig {
    pub function_calling_config: FunctionCallingConfig,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FunctionCallingConfig {
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_function_names: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Content {
    pub role: String,
    pub parts: Vec<Part>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FunctionCallPart {
    pub name: String,
    pub args: serde_json::Value,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FunctionResponsePart {
    pub name: String,
    pub response: serde_json::Value,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
#[serde(untagged)]
pub enum Part {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thought: Option<bool>,
    },
    FunctionCall {
        function_call: FunctionCallPart,
        #[serde(skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
    },
    FunctionResponse {
        function_response: FunctionResponsePart,
    },
    InlineData {
        inline_data: InlineDataPart,
    },
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct InlineDataPart {
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub data: String,
}

#[derive(Deserialize, Debug)]
pub struct GeminiErrorResponse {
    pub error: GeminiError,
}

#[derive(Deserialize, Debug)]
pub struct GeminiError {
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SystemInstruction {
    pub parts: Vec<Part>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GeminiResponse {
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub usage_metadata: Option<UsageMetadata>,
}

/// Usage metadata from Gemini API response
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UsageMetadata {
    pub prompt_token_count: i32,
    #[serde(default)]
    pub candidates_token_count: Option<i32>,
    pub total_token_count: i32,
    #[serde(default)]
    pub thoughts_token_count: Option<i32>,
    #[serde(default)]
    pub cached_content_token_count: Option<i32>,
}

/// Model ids Google has shut down (ai.google.dev/gemini-api/docs/deprecations,
/// checked 2026-11-20). They no longer answer, so they carry no pricing or
/// capability entry: a session or log that still names one resolves to
/// [`GeminiModel::Unknown`], which keeps its label readable.
fn retired(s: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "gemini-1.",
        "gemini-2.0-",
        "gemini-3-pro",
        "gemini-3.0-pro",
        "gemini-2.5-computer-use",
        "gemini-2.5-pro-preview-0",
        "gemini-2.5-flash-preview-0",
        "gemini-2.5-flash-lite-preview",
        "gemini-experimental",
        "gemini-robotics-er-1.",
        "deep-research-pro-preview",
    ];
    const EXACT: &[&str] = &[
        "gemini-pro",
        "gemini-3.1-flash-preview",
        "gemini-3.1-flash-lite-preview",
        "gemini-2.5-flash-preview-sep-2025",
    ];
    EXACT.contains(&s) || PREFIXES.iter().any(|p| s.starts_with(p))
}

/// Supported Gemini Models for Pricing
#[derive(Debug, PartialEq, Clone)]
pub enum GeminiModel {
    /// Gemini Helium (2026-12-18): 4 Hydrogen's successor; the slug has no `4-`.
    GeminiHelium,
    Gemini4Carbon,
    Gemini4Neon,
    Gemini4Hydrogen,
    Gemini4Argon,
    Gemini3_8Flash,
    /// Deprecated 2026-10-08; Google routes it to 3.8 Flash.
    Gemini3_7Flash,
    Gemini3_6Flash,
    /// Deprecated 2026-10-08; Google routes it to 3.6 Flash.
    Gemini3_5Flash,
    Gemini3_5FlashLite,
    Gemini3_1ProPreview,
    Gemini3_1FlashLite,
    Gemini3_0FlashPreview,
    /// Deprecated 2026-11-02; routed to 3.8 Flash from 2026-12-01.
    Gemini2_5Pro,
    /// Deprecated 2026-11-02; routed to 3.5 Flash Lite from 2026-12-01.
    Gemini2_5Flash,
    Gemini2_5FlashLite,

    Gemma3,
    NanoBanana,
    NanoBananaPro,
    Unknown(String),
}

impl GeminiModel {
    pub fn from_slug(slug: &str) -> Self {
        // Strip optional "models/" prefix if present, though usually handled by caller
        let s = slug.strip_prefix("models/").unwrap_or(slug);

        match s {
            _ if retired(s) => GeminiModel::Unknown(s.to_string()),

            // Gemini Helium: slug has no `4-`, so the `gemini-4-` guard below can't see it
            _ if s.starts_with("gemini-helium") => GeminiModel::GeminiHelium,

            // Gemini 4 Series - HIGHEST PRIORITY (Neon GA 2026-11-18,
            // Hydrogen GA 2026-11-12, Carbon GA 2026-11-10, Argon GA
            // 2026-10-13)
            _ if s.starts_with("gemini-4-carbon") => GeminiModel::Gemini4Carbon,
            _ if s.starts_with("gemini-4-neon") => GeminiModel::Gemini4Neon,
            _ if s.starts_with("gemini-4-hydrogen") => GeminiModel::Gemini4Hydrogen,
            _ if s.starts_with("gemini-4-argon") => GeminiModel::Gemini4Argon,
            // Unrecognized Gemini 4 variant: keep it Unknown so the generic
            // flash/pro heuristics below can't misprice it as a 3.x model
            // (P-013). `gemini_4` still recognizes it.
            _ if s.starts_with("gemini-4-") => Self::unknown(s),

            // Gemini 3.8 Series (GA 2026-09-02)
            _ if s.starts_with("gemini-3.8-flash") => GeminiModel::Gemini3_8Flash,

            // Gemini 3.7 Series (GA 2026-08-13)
            _ if s.starts_with("gemini-3.7-flash") => GeminiModel::Gemini3_7Flash,

            // Gemini 3.6 Series (GA 2026-07-21)
            _ if s.starts_with("gemini-3.6-flash") => GeminiModel::Gemini3_6Flash,

            // Gemini 3.5 Series (flash-lite must match before the flash prefix)
            _ if s.starts_with("gemini-3.5-flash-lite") => GeminiModel::Gemini3_5FlashLite,
            _ if s.starts_with("gemini-3.5-flash") => GeminiModel::Gemini3_5Flash,

            // Gemini 3.x Series - STRICT PREFIX MATCHING
            _ if s.starts_with("gemini-3.1-pro") => GeminiModel::Gemini3_1ProPreview,
            _ if s.starts_with("gemini-3.1-flash-lite") => GeminiModel::Gemini3_1FlashLite,
            _ if s.starts_with("gemini-3.0-flash") || s.starts_with("gemini-3-flash") => {
                GeminiModel::Gemini3_0FlashPreview
            }

            // Gemini 2.5 Series (flash-lite must match before the flash prefix)
            _ if s.starts_with("gemini-2.5-pro") => GeminiModel::Gemini2_5Pro,
            _ if s.starts_with("gemini-2.5-flash-lite") => GeminiModel::Gemini2_5FlashLite,
            _ if s.starts_with("gemini-2.5-flash") => GeminiModel::Gemini2_5Flash,

            // gemini-flash-latest points at 3.5 Flash since May 2026
            "gemini-flash-latest" => GeminiModel::Gemini3_5Flash,
            "gemini-flash-lite-latest" => GeminiModel::Gemini3_5FlashLite,

            // Nano & Gemma
            "nano-banana" => GeminiModel::NanoBanana,
            "nano-banana-pro" => GeminiModel::NanoBananaPro,

            // Strict match for Gemma3 variants
            _ if s.starts_with("gemma-3") || s.starts_with("gemma-3n") => GeminiModel::Gemma3,

            // Fallback Heuristics for Unknown/New Models
            _ if s.contains("nano") => GeminiModel::NanoBanana,
            _ if s.contains("gemma") => GeminiModel::Gemma3,
            _ if s.contains("flash-lite") => GeminiModel::Gemini3_5FlashLite, // 3.5 is current lite gen
            _ if s.contains("flash") => GeminiModel::Gemini3_8Flash,          // assume latest gen
            _ if s.contains("pro") => GeminiModel::Gemini3_1ProPreview,

            _ => Self::unknown(s),
        }
    }

    fn unknown(slug: &str) -> Self {
        tracing::warn!(
            "Unknown Gemini model slug encountered: '{}'. No cost will be reported.",
            slug
        );
        GeminiModel::Unknown(slug.to_string())
    }

    /// The Gemini 4 line: implicit caching only (cached input at 5% of the
    /// input rate), no `minimal` thinking level.
    /// Includes unrecognized `gemini-4-*` ids, which share the family's
    /// caching behaviour.
    fn gemini_4(&self) -> bool {
        match self {
            GeminiModel::GeminiHelium
            | GeminiModel::Gemini4Carbon
            | GeminiModel::Gemini4Neon
            | GeminiModel::Gemini4Hydrogen
            | GeminiModel::Gemini4Argon => true,
            GeminiModel::Unknown(slug) => slug.starts_with("gemini-4-"),
            _ => false,
        }
    }

    /// Per-1M-token (input, output) USD rates, or `None` for an unknown model
    /// (P-013: no fabricated or nearest-guess price). 2026-12-01: unknown
    /// models report no cost; thinking tokens are billed at the output rate.
    /// Manually maintained and subject
    /// to drift — re-verify against ai.google.dev/gemini-api/docs/pricing
    /// (see SYSTEM_PATTERNS P-013). Last verified: 2026-12-18 — added Gemini
    /// Helium ($1.50/$7.50, 1M context, 5 thinking levels, 4-family caching);
    /// re-checked 4 Carbon/Neon/Hydrogen, 3.8/3.6 Flash, 3.5 Flash-Lite, 3.1
    /// Pro, 3.1 Flash-Lite, 3 Flash and 2.5 Flash-Lite against
    /// aistudio.google.com/docs/pricing (all unchanged). Not re-verified: 3.5
    /// Flash, 3.7 Flash, 2.5 Flash/Pro (not on the page or deprecated).
    /// 2026-11-20: added Gemini 4 Neon
    /// ($3.00/$15.00, paid tier only) and 4 Hydrogen ($1.50/$7.50, has a free
    /// tier); dropped the models Google has shut down (see [`retired`]).
    /// 2026-11-10: added Gemini 4 Carbon (GA
    /// that day, paid tier only, same rates and dates as 4 Argon, implicit
    /// caching only). Before that, last verified 2026-10-15 — added Gemini
    /// 4 Argon (GA 2026-10-13, intro pricing through 2026-11-30, doubling
    /// 2026-12-01; paid tier only); confirmed 3.8 Flash and 3.1 Pro pricing
    /// unchanged from prior verification.
    pub fn get_rates(&self, prompt_tokens: i32) -> Option<(f64, f64)> {
        self.get_rates_at(prompt_tokens, chrono::Utc::now().date_naive())
    }

    /// Date-aware rate lookup: 4 Argon carries introductory pricing through
    /// 2026-11-30 that doubles on 2026-12-01; 3.8/3.7/3.6 Flash carry
    /// introductory pricing through 2026-12-31 that doubles on 2027-01-01.
    fn get_rates_at(&self, prompt_tokens: i32, today: chrono::NaiveDate) -> Option<(f64, f64)> {
        let rates = match self {
            // Gemini 4 Carbon (GA 2026-11-10) and 4 Argon (GA 2026-10-13),
            // priced alike: intro $2.00/$10.00 through 2026-11-30, then
            // $4.00/$20.00. No >200K prompt tier.
            GeminiModel::Gemini4Carbon | GeminiModel::Gemini4Argon => {
                let promo_end = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).expect("valid date");
                if today <= promo_end {
                    (2.00, 10.00)
                } else {
                    (4.00, 20.00)
                }
            }

            // Gemini 4 Neon (GA 2026-11-18) and 4 Hydrogen (GA 2026-11-12):
            // no intro pricing, no >200K prompt tier.
            GeminiModel::Gemini4Neon => (3.00, 15.00),
            GeminiModel::Gemini4Hydrogen => (1.50, 7.50),
            // Gemini Helium (2026-12-18): same flat rates as 4 Hydrogen.
            GeminiModel::GeminiHelium => (1.50, 7.50),

            // Gemini 3.8 (GA 2026-09-02), 3.7 (GA 2026-08-13) & 3.6
            // (GA 2026-07-21) Flash: intro $0.75/$3.75 through 2026-12-31,
            // then $1.50/$7.50
            GeminiModel::Gemini3_8Flash
            | GeminiModel::Gemini3_7Flash
            | GeminiModel::Gemini3_6Flash => {
                let promo_end = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).expect("valid date");
                if today <= promo_end {
                    (0.75, 3.75)
                } else {
                    (1.50, 7.50)
                }
            }

            // Gemini 3.5 Series
            GeminiModel::Gemini3_5Flash => (1.50, 9.00),
            GeminiModel::Gemini3_5FlashLite => (0.30, 2.50),

            // Gemini 3.x Series
            GeminiModel::Gemini3_1ProPreview => {
                if prompt_tokens > 200_000 {
                    (4.00, 18.00)
                } else {
                    (2.00, 12.00)
                }
            }
            GeminiModel::Gemini3_0FlashPreview => (0.50, 3.00),
            GeminiModel::Gemini3_1FlashLite => (0.25, 1.50),

            GeminiModel::Gemini2_5Pro => {
                if prompt_tokens > 200_000 {
                    (2.50, 15.00)
                } else {
                    (1.25, 10.00)
                }
            }
            GeminiModel::Gemini2_5Flash => (0.30, 2.50),
            GeminiModel::Gemini2_5FlashLite => (0.10, 0.40),

            GeminiModel::Gemma3 | GeminiModel::NanoBanana | GeminiModel::NanoBananaPro => {
                (0.00, 0.00)
            }

            // P-013: unknown model → no cost, never a nearest-guess price.
            GeminiModel::Unknown(_) => return None,
        };
        Some(rates)
    }

    /// Cached input is billed as a fraction of the standard input rate:
    /// 5% on the Gemini 4 line (e.g. Argon $0.10 vs $2.00), 10% elsewhere (e.g. 3.6 Flash: $0.15
    /// vs $1.50; 3.1 Pro: $0.20 vs $2.00; 2.5 Pro: $0.125 vs $1.25).
    pub fn cached_input_multiplier(&self) -> f64 {
        if self.gemini_4() {
            0.05
        } else {
            0.10
        }
    }

    /// Whether the model accepts explicit `cachedContents`. Gemini 4 only does
    /// implicit caching, so creating a cache for it would fail every turn.
    pub fn supports_explicit_caching(&self) -> bool {
        !self.gemini_4()
    }
}

/// The value Google documents for a function call the model didn't mint
/// itself (history carried over from another model or provider): it tells
/// the API to skip signature validation for that part.
const SKIP_SIGNATURE_VALIDATION: &str = "skip_thought_signature_validator";

/// True when a 400 says a function call has no thought signature at all
/// (Gemini 3 and 4 require one), as opposed to carrying a foreign one.
fn is_missing_thought_signature_error(body: &str) -> bool {
    body.to_ascii_lowercase().contains("missing a thought_signature")
}

/// Give every `FunctionCall` part that has no signature the documented
/// skip-validation value, leaving real signatures alone. For history whose
/// calls were made under another provider, or had their foreign signatures
/// stripped: Gemini 3 and 4 reject such a call outright.
fn fill_missing_thought_signatures(contents: &mut [Content]) {
    for content in contents.iter_mut() {
        for part in content.parts.iter_mut() {
            if let Part::FunctionCall {
                thought_signature, ..
            } = part
            {
                if thought_signature.as_deref().is_none_or(str::is_empty) {
                    *thought_signature = Some(SKIP_SIGNATURE_VALIDATION.to_string());
                }
            }
        }
    }
}

/// Clear `thoughtSignature` from every `FunctionCall` part of an already-built
/// Gemini request's `contents`. Belt-and-braces fallback for a mid-chat
/// provider switch: history can carry a signature minted by a different
/// provider, which Gemini rejects with a 400 naming the signature. Operates
/// on the native, already-cache-adjusted `Content`/`Part` list rather than
/// rebuilding from the neutral prompt, so it can't disturb any explicit
/// context-cache trimming already applied to `request_body`. Gemini's
/// `Part::Text { thought: Some(true), .. }` (thinking) variant carries no
/// signature field of its own, so only function-call parts need clearing.
fn strip_gemini_thought_signatures(contents: &mut [Content]) {
    for content in contents.iter_mut() {
        for part in content.parts.iter_mut() {
            if let Part::FunctionCall {
                thought_signature, ..
            } = part
            {
                *thought_signature = None;
            }
        }
    }
}

/// Calculate cost in USD based on model and token usage, or `None` for an
/// unknown model (P-013). Handles dynamic rates for Context Caching.
pub fn calculate_cost(model: &str, usage: &UsageMetadata) -> Option<f64> {
    let gemini_model = GeminiModel::from_slug(model);
    let (input_rate, output_rate) = gemini_model.get_rates(usage.prompt_token_count)?;

    // Safety check for cached tokens
    let cached_tokens = usage.cached_content_token_count.unwrap_or(0);
    // prompt_token_count includes cached tokens, so we determine standard input tokens by subtracting
    let standard_input_tokens = (usage.prompt_token_count - cached_tokens).max(0);

    let cached_rate = input_rate * gemini_model.cached_input_multiplier();

    let input_cost = (standard_input_tokens as f64 / 1_000_000.0) * input_rate;
    let cached_cost = (cached_tokens as f64 / 1_000_000.0) * cached_rate;

    // `thoughtsTokenCount` is reported separately from
    // `candidatesTokenCount`, and both are billed at the output rate.
    let output_tokens =
        usage.candidates_token_count.unwrap_or(0) + usage.thoughts_token_count.unwrap_or(0);
    let output_cost = (output_tokens as f64 / 1_000_000.0) * output_rate;

    Some(input_cost + cached_cost + output_cost)
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub content: ContentResponse,
    #[allow(dead_code)]
    pub finish_reason: Option<String>,
}

#[derive(Deserialize, Debug)]
pub struct ContentResponse {
    #[serde(default)]
    pub parts: Vec<PartResponse>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FunctionCall {
    pub name: String,
    pub args: serde_json::Value,
    pub thought_signature: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PartResponse {
    #[serde(default)]
    pub text: String,
    pub function_call: Option<FunctionCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
    #[serde(default)]
    pub thought: Option<bool>,
}

use crate::llm::convert::LlmFormatConverter;
use crate::llm::convert::StreamEvent;

impl LlmFormatConverter for GeminiConnector {
    fn to_native_request(&self, prompt: &LlmPrompt, _streaming: bool) -> serde_json::Value {
        let mut contents: Vec<Content> = Vec::new();

        for msg in &prompt.messages {
            // Mid-conversation system messages (ledger entries, turn-scoped
            // tails) have no Gemini role of their own: they ride as user text
            // marked as context, merged into the adjacent user turn below.
            let is_system = msg.role == crate::llm::ChatRole::System;
            let mut parts = Vec::new();
            for block in &msg.content {
                match block {
                    crate::llm::ContentBlock::Text { text } => {
                        parts.push(Part::Text {
                            text: if is_system {
                                crate::llm::convert::context_text(text)
                            } else {
                                text.clone()
                            },
                            thought: None,
                        });
                    }
                    crate::llm::ContentBlock::Thinking { text, signature: _ } => {
                        parts.push(Part::Text {
                            text: text.clone(),
                            thought: Some(true),
                        });
                        // Gemini doesn't take the signature back in a simple text part usually,
                        // but if we were continuing a thought it might be needed elsewhere.
                    }
                    crate::llm::ContentBlock::ToolCall {
                        id: _,
                        name,
                        arguments,
                        signature,
                    } => {
                        // Name is already sanitized by prompt_builder's get_prefixed_tool_name.
                        // Do NOT re-sanitize — sanitize_tool_name would convert hyphens to
                        // underscores, breaking consistency with tool declarations.
                        parts.push(Part::FunctionCall {
                            function_call: FunctionCallPart {
                                name: name.clone(),
                                args: arguments.clone(),
                            },
                            thought_signature: signature.clone(),
                        });
                    }
                    crate::llm::ContentBlock::ToolResult {
                        call_id: _,
                        name,
                        content,
                    } => {
                        // Gemini requires `response` to be a Protobuf Struct (JSON object).
                        // Wrap non-object values (arrays, strings, etc.) in {"result": ...}.
                        let response_value = if content.is_object() {
                            content.clone()
                        } else {
                            serde_json::json!({ "result": content })
                        };
                        // Name is already sanitized by prompt_builder's get_prefixed_tool_name.
                        parts.push(Part::FunctionResponse {
                            function_response: FunctionResponsePart {
                                name: name.clone(),
                                response: response_value,
                            },
                        });
                    }
                    crate::llm::ContentBlock::Image { mime_type, data } => {
                        parts.push(Part::InlineData {
                            inline_data: InlineDataPart {
                                mime_type: mime_type.clone(),
                                data: data.clone(),
                            },
                        });
                    }
                }
            }

            let role_str = match msg.role {
                crate::llm::ChatRole::User => "user".to_string(),
                crate::llm::ChatRole::Assistant => "model".to_string(),
                crate::llm::ChatRole::Tool => "user".to_string(), // Gemini uses 'user' role for tool results
                crate::llm::ChatRole::System => "user".to_string(), // Context text; merged below
            };

            // Merge consecutive same-role Content objects (Gemini API requirement).
            // The API strictly requires alternating user/model roles; consecutive
            // same-role entries cause 400 errors. This restores the v0.9.48
            // `add_to_prompt` closure behavior that was lost in the abstraction refactor.
            if let Some(last) = contents.last_mut() {
                if last.role == role_str {
                    last.parts.extend(parts);
                    continue;
                }
            }
            contents.push(Content {
                role: role_str,
                parts,
            });
        }

        // Gemini rejects requests with more than 128 tool declarations. Pick
        // which tools stay (built-ins and tools in use win, bulk Composio
        // discoveries go first) and tell the model what's missing.
        const GEMINI_TOOL_LIMIT: usize = 128;
        let tool_cap = prompt.cap_tool_count(GEMINI_TOOL_LIMIT);
        if let Some(cap) = &tool_cap {
            tracing::warn!(
                "Tool count ({}) exceeds Gemini limit ({}). Withheld {}: {}",
                prompt.tools.len(),
                GEMINI_TOOL_LIMIT,
                cap.dropped.len(),
                crate::log_utils::cap_list(&cap.dropped, 5)
            );
        }
        let system_text = match (&prompt.system, &tool_cap) {
            (Some(s), Some(cap)) => Some(format!("{s}{}", cap.note)),
            (None, Some(cap)) => Some(cap.note.trim_start().to_string()),
            (s, None) => s.clone(),
        };
        let system_instruction = system_text.map(|text| SystemInstruction {
            parts: vec![Part::Text { text, thought: None }],
        });

        let tools = if prompt.tools.is_empty() {
            None
        } else {
            let sent_tools: Vec<&crate::llm::ToolDefinition> = match &tool_cap {
                Some(cap) => cap.keep.iter().map(|&i| &prompt.tools[i]).collect(),
                None => prompt.tools.iter().collect(),
            };
            // Route through Gemini schema sanitizer for type coercion, array-items fix, enum stripping
            let mut function_declarations = Vec::new();
            for t in sent_tools {
                let sanitized_name =
                    crate::gemini::convert::get_prefixed_tool_name(&t.server_name, &t.name);

                // Use the existing Gemini schema sanitizer for robust conversion
                match crate::gemini::convert::convert_schema(&t.parameters) {
                    Ok(gemini_schema) => {
                        match serde_json::to_value(
                            &crate::gemini::types::GeminiFunctionDeclaration {
                                name: sanitized_name,
                                description: if t.description.is_empty() {
                                    None
                                } else {
                                    Some(t.description.clone())
                                },
                                parameters: Some(gemini_schema),
                            },
                        ) {
                            Ok(tool_value) => function_declarations.push(tool_value),
                            Err(e) => tracing::warn!(
                                "Tool '{}' serialization failed: {}. Skipping.",
                                t.name,
                                e
                            ),
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            "Tool '{}:{}' incompatible with Gemini: {}. Skipping.",
                            t.server_name,
                            t.name,
                            e
                        );
                    }
                }
            }

            if function_declarations.is_empty() {
                None
            } else {
                Some(vec![Tool {
                    function_declarations,
                }])
            }
        };

        // Determine tool config
        let tool_config = if tools.is_some() {
            Some(ToolConfig {
                function_calling_config: FunctionCallingConfig {
                    mode: "AUTO".to_string(),
                    allowed_function_names: None,
                },
            })
        } else {
            None
        };

        // Build thinking config based on model and settings
        let mut model_slug = self.config.chat_model.clone();
        if model_slug.starts_with("models/") {
            model_slug = model_slug.strip_prefix("models/").unwrap().to_string();
        }
        let gemini_model = GeminiModel::from_slug(&model_slug);

        // Thinking disabled still sends an explicit floor: omitting the
        // config leaves Gemini 3/4 at their default (medium/high) thinking.
        let thinking_config = if self.config.thinking_enabled {
            gemini_model
                .enabled_thinking_config(&self.config.thinking_level, self.config.thinking_budget)
        } else {
            gemini_model.minimal_thinking_config()
        };
        let generation_config = GenerationConfig::with_thinking(thinking_config);

        let request = GeminiRequest {
            contents,
            tools,
            system_instruction,
            tool_config,
            generation_config,
            cached_content: None,
        };

        serde_json::to_value(request).unwrap_or(serde_json::Value::Null)
    }

    fn parse_stream_chunk(&self, chunk: &str) -> Vec<StreamEvent> {
        let mut events = Vec::new();

        // Gemini SSE format is typically data: {...}
        let json_str = if let Some(stripped) = chunk.strip_prefix("data: ") {
            stripped
        } else {
            chunk
        };

        if json_str.trim() == "[DONE]" {
            events.push(StreamEvent::Done);
            return events;
        }

        match serde_json::from_str::<GeminiResponse>(json_str) {
            Ok(parsed) => {
                if let Some(candidate) = parsed.candidates.first() {
                    for part in &candidate.content.parts {
                        if let Some(fc) = &part.function_call {
                            // Pass the raw sanitized name through — resolution happens
                            // in generate_content_stream via lookup, not by splitting.
                            // GAP 4: Match old merge order — prefer part-level over fc-level
                            events.push(StreamEvent::ToolCall {
                                id: "gemini".to_string(),
                                name: fc.name.clone(),
                                server_name: None,
                                arguments: fc.args.clone(),
                                signature: part
                                    .thought_signature
                                    .clone()
                                    .or(fc.thought_signature.clone()),
                            });
                        } else if part.thought.unwrap_or(false) && !part.text.is_empty() {
                            events.push(StreamEvent::Thinking {
                                text: part.text.clone(),
                                signature: part.thought_signature.clone(),
                            });
                        } else if !part.text.is_empty() {
                            // GAP 2: Apply unparse_json_response for wrapped JSON text
                            let (content, thought_summary) = if part.text.trim().starts_with('{')
                                && part.text.trim().ends_with('}')
                            {
                                unparse_json_response(&part.text)
                            } else {
                                (part.text.clone(), None)
                            };
                            if !content.is_empty() {
                                events.push(StreamEvent::Text { content });
                            }
                            if let Some(summary) = thought_summary {
                                events.push(StreamEvent::Thinking {
                                    text: summary,
                                    signature: None,
                                });
                            }
                        }
                    }
                }
                if let Some(usage) = parsed.usage_metadata {
                    let model = self.config.chat_model.clone();
                    let cost = calculate_cost(&model, &usage);
                    events.push(StreamEvent::Usage(UsageData {
                        prompt_tokens: usage.prompt_token_count,
                        completion_tokens: usage.candidates_token_count.unwrap_or(0),
                        total_tokens: usage.total_token_count,
                        cached_content_tokens: usage.cached_content_token_count,
                        cache_creation_tokens: None,
                        thoughts_tokens: usage.thoughts_token_count,
                        cost,
                    }));
                }
            }
            Err(e) => {
                // If it's not a full GeminiResponse, it might be an error or a malformed chunk
                if json_str.contains("error") {
                    if let Ok(err) = serde_json::from_str::<GeminiErrorResponse>(json_str) {
                        events.push(StreamEvent::Error {
                            message: err.error.message,
                        });
                    }
                } else {
                    // Possible partial JSON or other SSE noise
                    tracing::trace!("Failed to parse Gemini chunk: {} ({} bytes)", e, json_str.len());
                }
            }
        }

        events
    }

    fn convert_mcp_tool(
        &self,
        tool: &rmcp::model::Tool,
        server_name: &str,
    ) -> Result<crate::llm::ToolDefinition, String> {
        Ok(crate::llm::ToolDefinition::from_mcp(tool, server_name))
    }

    fn sanitize_tool_name(&self, name: &str) -> String {
        // Gemini restricted characters: a-z, A-Z, 0-9, _, and max 63 chars
        let mut sanitized: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();

        if sanitized.len() > 63 {
            sanitized.truncate(63);
        }
        sanitized
    }

    fn original_tool_name(&self, sanitized: &str) -> Option<String> {
        // The resolved_tool_call logic handles this more robustly
        Some(sanitized.to_string())
    }

    fn max_tools(&self) -> usize {
        128
    }
}

impl GeminiConnector {
    /// Resolve a sanitized tool name back into (server_name, tool_name).
    ///
    /// When `mcp_context` is available, uses prefix-matching against known servers
    /// for lossless resolution (handles server names containing underscores like
    /// `composio-native`). Falls back to first-underscore split when no context.
    fn resolve_tool_call(
        &self,
        sanitized_name: &str,
        mcp_context: &Option<crate::mcp::manager::McpContext>,
    ) -> (String, String) {
        // Prefer lossless prefix-matching against known servers
        if let Some(ctx) = mcp_context {
            for server in &ctx.servers {
                let server_prefix = format!(
                    "{}_",
                    crate::gemini::convert::sanitize_function_name(
                        crate::gemini::convert::normalize_server_name(&server.name)
                    )
                );
                if sanitized_name.starts_with(&server_prefix) {
                    return (
                        server.name.clone(),
                        sanitized_name[server_prefix.len()..].to_string(),
                    );
                }
            }
        }
        // Fallback: first underscore split (fragile for multi-underscore server names)
        if let Some(pos) = sanitized_name.find('_') {
            let server = sanitized_name[..pos].to_string();
            let tool = sanitized_name[pos + 1..].to_string();
            (server, tool)
        } else {
            ("unknown".to_string(), sanitized_name.to_string())
        }
    }
}

// Trait moved to src/llm/mod.rs

pub struct GeminiConnector {
    config: GeminiConfig,
    base_url: String,
    cache_store: Arc<Mutex<crate::llm::gemini_cache::GeminiCacheStore>>,
}

/// Thinking configuration variants per Google AI docs
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ThinkingConfigStyle {
    /// Gemini Helium - uses thinkingLevel: minimal|low|medium|high|xhigh
    LevelHelium,
    /// Gemini 3.x Pro - uses thinkingLevel: low|high
    LevelPro,
    /// Gemini 3.x Flash - uses thinkingLevel: minimal|low|medium|high
    LevelFlash,
    /// Gemini 2.x - uses thinkingBudget (token count)
    Budget,
    /// Not supported (1.x and older)
    None,
}

impl GeminiModel {
    /// Returns true if this model supports thinking/reasoning features
    /// Source: <https://ai.google.dev/gemini-api/docs/thinking>
    #[allow(dead_code)] // Used in tests and available for future UI integration
    pub fn supports_thinking(&self) -> bool {
        !matches!(self.thinking_config_style(), ThinkingConfigStyle::None)
    }

    /// Returns the thinking config style for this model
    pub fn thinking_config_style(&self) -> ThinkingConfigStyle {
        match self {
            GeminiModel::GeminiHelium => ThinkingConfigStyle::LevelHelium,
            // Gemini 4: thinkingLevel without `minimal`, like the Pro line
            // (Neon and Hydrogen add `xhigh`, see `valid_thinking_levels`).
            GeminiModel::Gemini4Carbon
            | GeminiModel::Gemini4Neon
            | GeminiModel::Gemini4Hydrogen
            | GeminiModel::Gemini4Argon
            | GeminiModel::Gemini3_1ProPreview => ThinkingConfigStyle::LevelPro,
            GeminiModel::Gemini3_8Flash
            | GeminiModel::Gemini3_7Flash
            | GeminiModel::Gemini3_6Flash
            | GeminiModel::Gemini3_5Flash
            | GeminiModel::Gemini3_5FlashLite
            | GeminiModel::Gemini3_1FlashLite
            | GeminiModel::Gemini3_0FlashPreview => ThinkingConfigStyle::LevelFlash,
            GeminiModel::Gemini2_5Pro
            | GeminiModel::Gemini2_5Flash
            | GeminiModel::Gemini2_5FlashLite => ThinkingConfigStyle::Budget,
            _ => ThinkingConfigStyle::None,
        }
    }

    /// Thinking config for a chat turn with thinking enabled. An unsupported
    /// `level` falls back to "high", which every level style accepts.
    pub fn enabled_thinking_config(
        &self,
        level: &str,
        budget: Option<i32>,
    ) -> Option<ThinkingConfig> {
        match self.thinking_config_style() {
            ThinkingConfigStyle::LevelHelium
            | ThinkingConfigStyle::LevelPro
            | ThinkingConfigStyle::LevelFlash => {
                let level = if self.valid_thinking_levels().contains(&level) {
                    level
                } else {
                    "high"
                };
                Some(ThinkingConfig {
                    thinking_level: Some(level.to_string()),
                    thinking_budget: None,
                    include_thoughts: Some(true),
                })
            }
            ThinkingConfigStyle::Budget => Some(ThinkingConfig {
                thinking_level: None,
                thinking_budget: budget,
                include_thoughts: Some(true),
            }),
            ThinkingConfigStyle::None => None,
        }
    }

    /// Lowest-effort thinking config the model accepts, with thoughts hidden.
    /// Used when thinking is disabled and for utility calls (summaries, tool
    /// selection): omitting the config leaves Gemini 3/4 at their default
    /// medium/high thinking, wasting tokens and latency.
    ///
    /// `minimal` is sent only where Google's thinking page lists it (checked
    /// 2026-12-01): Gemini 4, the Pro line and 3.8 Flash (which 3.7 Flash is
    /// routed to) reject it and get `low`. The 2.5 line gets no config: its
    /// deprecated models are routed to 3.x models from 2026-12-01, where a
    /// zero `thinkingBudget` isn't known to be accepted.
    pub fn minimal_thinking_config(&self) -> Option<ThinkingConfig> {
        let level = match self.thinking_config_style() {
            ThinkingConfigStyle::LevelFlash => match self {
                GeminiModel::Gemini3_8Flash | GeminiModel::Gemini3_7Flash => "low",
                _ => "minimal",
            },
            ThinkingConfigStyle::LevelHelium => "minimal",
            ThinkingConfigStyle::LevelPro => "low",
            ThinkingConfigStyle::Budget | ThinkingConfigStyle::None => return None,
        };
        Some(ThinkingConfig {
            thinking_level: Some(level.to_string()),
            thinking_budget: None,
            include_thoughts: Some(false),
        })
    }

    /// Returns the official human-readable name for this model
    pub fn display_name(&self) -> String {
        match self {
            GeminiModel::Gemini4Carbon => "Gemini 4 Carbon".to_string(),
            GeminiModel::Gemini4Neon => "Gemini 4 Neon".to_string(),
            GeminiModel::Gemini4Hydrogen => "Gemini 4 Hydrogen".to_string(),
            GeminiModel::Gemini4Argon => "Gemini 4 Argon".to_string(),
            GeminiModel::GeminiHelium => "Gemini Helium".to_string(),
            GeminiModel::Gemini3_8Flash => "Gemini 3.8 Flash".to_string(),
            GeminiModel::Gemini3_7Flash => "Gemini 3.7 Flash".to_string(),
            GeminiModel::Gemini3_6Flash => "Gemini 3.6 Flash".to_string(),
            GeminiModel::Gemini3_5Flash => "Gemini 3.5 Flash".to_string(),
            GeminiModel::Gemini3_5FlashLite => "Gemini 3.5 Flash Lite".to_string(),
            GeminiModel::Gemini3_1ProPreview => "Gemini 3.1 Pro".to_string(),
            GeminiModel::Gemini3_1FlashLite => "Gemini 3.1 Flash Lite".to_string(),
            GeminiModel::Gemini3_0FlashPreview => "Gemini 3 Flash".to_string(),
            GeminiModel::Gemini2_5Pro => "Gemini 2.5 Pro".to_string(),
            GeminiModel::Gemini2_5Flash => "Gemini 2.5 Flash".to_string(),
            GeminiModel::Gemini2_5FlashLite => "Gemini 2.5 Flash Lite".to_string(),
            GeminiModel::NanoBanana => "Nano Banana (Image · Planned)".to_string(),
            GeminiModel::NanoBananaPro => "Nano Banana Pro (Image · Planned)".to_string(),
            GeminiModel::Gemma3 => "Gemma 3".to_string(),
            GeminiModel::Unknown(slug) => {
                // Fallback for unknown slugs:
                // 1. Strip models/ prefix
                // 2. Replace - and _ with space
                // 3. Title case words
                let clean_slug = slug.strip_prefix("models/").unwrap_or(slug);
                clean_slug
                    .replace("-", " ")
                    .replace("_", " ")
                    .split_whitespace()
                    .map(|word| {
                        let mut c = word.chars();
                        match c.next() {
                            None => String::new(),
                            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                        }
                    })
                    .collect::<Vec<String>>()
                    .join(" ")
            }
        }
    }

    /// Valid thinking levels: the Flash line has `minimal`, the Pro line and
    /// Gemini 4 don't, and 4 Neon / 4 Hydrogen add `xhigh`.
    pub fn valid_thinking_levels(&self) -> &'static [&'static str] {
        if matches!(self, GeminiModel::Gemini4Neon | GeminiModel::Gemini4Hydrogen) {
            return &["low", "medium", "high", "xhigh"];
        }
        match self.thinking_config_style() {
            ThinkingConfigStyle::LevelHelium => &["minimal", "low", "medium", "high", "xhigh"],
            ThinkingConfigStyle::LevelPro => &["low", "medium", "high"],
            ThinkingConfigStyle::LevelFlash => &["minimal", "low", "medium", "high"],
            _ => &[],
        }
    }

    /// Returns the canonical API slug for this model.
    /// This is the authoritative source for model identifiers sent to the API.
    pub fn canonical_slug(&self) -> &str {
        match self {
            GeminiModel::Gemini4Carbon => "gemini-4-carbon",
            GeminiModel::Gemini4Neon => "gemini-4-neon",
            GeminiModel::Gemini4Hydrogen => "gemini-4-hydrogen",
            GeminiModel::Gemini4Argon => "gemini-4-argon",
            GeminiModel::GeminiHelium => "gemini-helium",
            GeminiModel::Gemini3_8Flash => "gemini-3.8-flash",
            GeminiModel::Gemini3_7Flash => "gemini-3.7-flash",
            GeminiModel::Gemini3_6Flash => "gemini-3.6-flash",
            GeminiModel::Gemini3_5Flash => "gemini-3.5-flash",
            GeminiModel::Gemini3_5FlashLite => "gemini-3.5-flash-lite",
            GeminiModel::Gemini3_1ProPreview => "gemini-3.1-pro-preview",
            GeminiModel::Gemini3_1FlashLite => "gemini-3.1-flash-lite",
            GeminiModel::Gemini3_0FlashPreview => "gemini-3-flash-preview",
            GeminiModel::Gemini2_5Pro => "gemini-2.5-pro",
            GeminiModel::Gemini2_5Flash => "gemini-2.5-flash",
            GeminiModel::Gemini2_5FlashLite => "gemini-2.5-flash-lite",
            GeminiModel::Gemma3 => "gemma-3",
            GeminiModel::NanoBanana => "nano-banana",
            GeminiModel::NanoBananaPro => "nano-banana-pro",
            GeminiModel::Unknown(slug) => slug,
        }
    }

    /// Returns the context window size in tokens for this model.
    /// Source: https://ai.google.dev/gemini-api/docs/models
    pub fn context_window_tokens(&self) -> usize {
        match self {
            // Gemma/Nano: smaller windows
            GeminiModel::Gemma3 => 128_000,
            GeminiModel::NanoBanana | GeminiModel::NanoBananaPro => 32_000,
            // Every current Gemini text model has a 1M window (Gemini 4:
            // 1,048,576 shared by input, thinking and output).
            _ => 1_000_000,
        }
    }

    /// Returns the API version this model requires.
    /// Centralizes version routing so model-specific overrides are trivial.
    pub fn api_version(&self) -> &'static str {
        // Currently all models use v1beta.
        // When Google migrates models to v1 or v1alpha, update here.
        "v1beta"
    }
}

/// Process-wide Gemini cache store. Shared across connector instances so that
/// server-side cachedContents entries survive connector rebuilds (settings
/// changes, per-session provider/model overrides) instead of being orphaned
/// until their TTL expires.
fn shared_cache_store() -> Arc<Mutex<crate::llm::gemini_cache::GeminiCacheStore>> {
    static STORE: std::sync::OnceLock<Arc<Mutex<crate::llm::gemini_cache::GeminiCacheStore>>> =
        std::sync::OnceLock::new();
    STORE
        .get_or_init(|| Arc::new(Mutex::new(crate::llm::gemini_cache::GeminiCacheStore::new())))
        .clone()
}

impl GeminiConnector {
    pub fn new(config: GeminiConfig) -> Self {
        Self {
            config,
            base_url: "https://generativelanguage.googleapis.com".to_string(),
            cache_store: Arc::new(Mutex::new(crate::llm::gemini_cache::GeminiCacheStore::new())),
        }
    }

    /// Production constructor: uses the process-wide shared cache store.
    /// Tests use `new()` to keep cache state isolated per instance.
    pub fn new_shared(config: GeminiConfig) -> Self {
        Self {
            config,
            base_url: "https://generativelanguage.googleapis.com".to_string(),
            cache_store: shared_cache_store(),
        }
    }

    #[cfg(test)]
    pub fn with_base_url(mut self, base_url: String) -> Self {
        self.base_url = base_url;
        self
    }

    /// Resolve the API key from config or the `GEMINI_API_KEY` environment variable.
    /// Returns `Err` if neither source provides a key.
    fn resolve_api_key(&self) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(key) = self.config.api_key.clone() {
            return Ok(key);
        }
        match std::env::var("GEMINI_API_KEY") {
            Ok(key) => Ok(key),
            Err(_) => Err(Box::new(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "GEMINI_API_KEY not configured",
            )) as Box<dyn std::error::Error + Send + Sync>),
        }
    }

    /// Helper to build the correct API endpoint for a given model.
    /// Derives the API version dynamically from the model via struct-based authority.
    /// If model name already includes "models/" prefix (from API), use it directly.
    /// Otherwise, prepend "models/" for backward compatibility.
    /// The API key is NOT part of the URL — attach it with `with_gemini_key`.
    fn build_model_endpoint(&self, model: &str, action: &str) -> String {
        let gemini_model = GeminiModel::from_slug(model);
        let api_version = gemini_model.api_version();
        let model_path = if model.starts_with("models/") {
            model.to_string()
        } else {
            format!("models/{}", model)
        };
        format!(
            "{}/{}/{}:{}",
            self.base_url, api_version, model_path, action
        )
    }

    /// Minimal thinking config for utility calls on the summary model.
    fn summary_minimal_thinking_config(&self) -> Option<ThinkingConfig> {
        GeminiModel::from_slug(&self.config.summary_model).minimal_thinking_config()
    }

    /// Select the most useful tools from a large toolkit using LLM
    pub async fn select_tools_for_toolkit(
        &self,
        request: &crate::mcp::tool_selection::ToolSelectionRequest,
    ) -> Result<
        crate::mcp::tool_selection::ToolSelectionResponse,
        Box<dyn std::error::Error + Send + Sync>,
    > {
        use crate::mcp::tool_selection::{build_selection_prompt, parse_selection_response};

        tracing::info!(
            model = %self.config.summary_model,
            toolkit = %request.toolkit_name,
            tool_count = %request.available_tools.len(),
            max_tools = %request.max_tools,
            "LLM: Selecting tools for toolkit"
        );

        let api_key = self.resolve_api_key().map_err(|e| {
            tracing::warn!("Skipping tool selection: {}", e);
            e
        })?;

        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .expect("Failed to build reqwest client");

        let prompt = build_selection_prompt(request);

        let request_body = GeminiRequest {
            contents: vec![Content {
                role: "user".to_string(),
                parts: vec![Part::Text {
                    text: prompt,
                    thought: None,
                }],
            }],
            tools: None,
            system_instruction: None,
            tool_config: None,
            generation_config: GenerationConfig::with_thinking(
                self.summary_minimal_thinking_config(),
            ),
            cached_content: None,
        };

        let url =
            self.build_model_endpoint(&self.config.summary_model, "generateContent");

        let response = with_gemini_key(client.post(&url), &api_key)
            .json(&request_body)
            .send()
            .await
            .map_err(boxed_net_err)?;

        if !response.status().is_success() {
            let status = response.status();
            let body_text = response
                .text()
                .await
                .unwrap_or_else(|_| "Failed to read error body".to_string());
            tracing::error!("Gemini API Error [{}]: {}", status, crate::log_utils::truncate_for_log(&body_text, crate::log_utils::LOG_BODY_MAX_CHARS));
            return Err(Box::new(std::io::Error::other(format!(
                "API request failed with status {}: {}",
                status, body_text
            ))) as Box<dyn std::error::Error + Send + Sync>);
        }

        let response_json: GeminiResponse = response
            .json()
            .await
            .map_err(boxed_net_err)?;

        if let Some(candidate) = response_json.candidates.first() {
            if let Some(part) = candidate.content.parts.first() {
                tracing::trace!("Raw LLM tool selection response: {} chars", part.text.len());

                match parse_selection_response(&part.text) {
                    Ok(selection) => {
                        tracing::debug!(
                            "Tool selection complete: {} tools selected - {}",
                            selection.selected_tools.len(),
                            selection.reasoning
                        );
                        return Ok(selection);
                    }
                    Err(e) => {
                        tracing::error!("Failed to parse tool selection response: {}", e);
                        return Err(
                            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
                                as Box<dyn std::error::Error + Send + Sync>,
                        );
                    }
                }
            }
        }

        Err(Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "No response from LLM for tool selection",
        )) as Box<dyn std::error::Error + Send + Sync>)
    }

    /// Generate content (non-streaming)
    pub async fn generate_content(
        &self,
        request: GeminiRequest,
    ) -> Result<GeminiResponse, Box<dyn std::error::Error + Send + Sync>> {
        let api_key = self.resolve_api_key()?;

        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_default();

        let mut model = self.config.chat_model.clone();
        if model.starts_with("models/") {
            model = model.strip_prefix("models/").unwrap().to_string();
        }

        // Use the helper for standardizing
        let url = self.build_model_endpoint(&model, "generateContent");

        let response = with_gemini_key(client.post(&url), &api_key)
            .json(&request)
            .send()
            .await
            .map_err(boxed_net_err)?;

        if !response.status().is_success() {
            let status = response.status();
            let body_text = response.text().await.unwrap_or_default();

            // Try to parse structured error
            if let Ok(error_response) = serde_json::from_str::<GeminiErrorResponse>(&body_text) {
                return Err(Box::new(std::io::Error::other(format!(
                    "Gemini API Error [{}]: {}",
                    status, error_response.error.message
                )))
                    as Box<dyn std::error::Error + Send + Sync>);
            } else {
                return Err(Box::new(std::io::Error::other(format!(
                    "Gemini API Error [{}]: {}",
                    status, body_text
                )))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
        }

        let response_json: GeminiResponse = response
            .json()
            .await
            .map_err(boxed_net_err)?;

        Ok(response_json)
    }
}

#[async_trait]
impl LlmConnector for GeminiConnector {
    async fn generate_content_stream(
        &self,
        prompt_data: LlmPrompt,
        tx: mpsc::UnboundedSender<StreamMessage>,
        mcp_context: Option<McpContext>,
        session_id: Option<String>,
    ) {
        let api_key = match self.resolve_api_key() {
            Ok(key) => key,
            Err(_) => {
                tracing::error!("GEMINI_API_KEY not set in settings or environment");
                let _ = tx.send(StreamMessage::Error {
                    message: "⚠️ **API Key Not Configured**\n\nPlease set your Gemini API key in Settings → AI Model to use Hobbes.".to_string(),
                });
                return;
            }
        };

        let mut model = self.config.chat_model.clone();
        if model.starts_with("models/") {
            model = model.strip_prefix("models/").unwrap().to_string();
        }

        tracing::info!(model = %model, "LLM: Generating content stream (Refactored)");

        const MAX_RETRIES: u32 = 2;
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(600))
            .build()
            .expect("Failed to build reqwest client");

        // Convert neutral prompt to native request once as a base
        let native_request_val = self.to_native_request(&prompt_data, true);
        let mut request_body: GeminiRequest = match serde_json::from_value(native_request_val) {
            Ok(req) => req,
            Err(e) => {
                let _ = tx.send(StreamMessage::Error {
                    message: format!("Failed to build Gemini request: {}", e),
                });
                return;
            }
        };

        // Explicit Context Caching check/create
        let mut cache_entry_opt = None;
        if self.config.context_caching_enabled
            && GeminiModel::from_slug(&model).supports_explicit_caching()
        {
            if let Some(ref sess_id) = session_id {
                if request_body.contents.len() > 1 {
                    let prefix_contents =
                        &request_body.contents[0..request_body.contents.len() - 1];
                    let prefix_hash = crate::llm::gemini_cache::compute_prefix_hash(
                        request_body.system_instruction.as_ref(),
                        request_body.tools.as_deref(),
                        prefix_contents,
                    );

                    let key_fp = crate::llm::gemini_cache::key_fingerprint(&api_key);
                    let mut store = self.cache_store.lock().await;
                    store.cleanup_expired();
                    if let Some(entry) = store.get_valid_cache(sess_id, &model, prefix_hash, key_fp)
                    {
                        cache_entry_opt = Some(entry.clone());
                    } else {
                        let chars_per_token =
                            self.config.context_tuning.chars_per_token.unwrap_or(
                                crate::context::token_estimator::DEFAULT_CHARS_PER_TOKEN,
                            );

                        let system_tokens = prompt_data.system.as_ref().map_or(0, |s| {
                            crate::context::token_estimator::estimate_tokens_with_ratio(
                                s,
                                chars_per_token,
                            )
                        });
                        let tool_tokens: usize = prompt_data
                            .tools
                            .iter()
                            .map(|t| {
                                crate::context::token_estimator::estimate_tool_definition_tokens(
                                    t,
                                    chars_per_token,
                                )
                            })
                            .sum();
                        let prefix_messages_tokens: usize = prompt_data
                            .messages
                            .iter()
                            .take(prompt_data.messages.len().saturating_sub(1))
                            .map(|m| {
                                crate::context::token_estimator::estimate_message_tokens_with_ratio(
                                    m,
                                    chars_per_token,
                                )
                            })
                            .sum();

                        let estimated_prefix_tokens =
                            system_tokens + tool_tokens + prefix_messages_tokens;

                        if estimated_prefix_tokens >= 4096 {
                            let system_instr = request_body.system_instruction.clone();
                            let t_list = request_body.tools.clone();
                            let contents_prefix = prefix_contents.to_vec();

                            drop(store); // release lock during network request

                            match crate::llm::gemini_cache::api_create_cache(
                                &client,
                                &self.base_url,
                                &api_key,
                                &model,
                                sess_id,
                                system_instr,
                                t_list,
                                contents_prefix,
                                self.config.cache_ttl_seconds,
                                prefix_hash,
                                key_fp,
                            )
                            .await
                            {
                                Ok(new_entry) => {
                                    let mut store_lock = self.cache_store.lock().await;
                                    store_lock.insert_entry(sess_id.clone(), new_entry.clone());
                                    cache_entry_opt = Some(new_entry);
                                }
                                Err(e) => {
                                    tracing::warn!("Gemini Context Caching: failed to create cache: {}. Proceeding without cache.", e);
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(entry) = cache_entry_opt {
            request_body.cached_content = Some(entry.cache_id.clone());
            request_body.system_instruction = None;
            request_body.tools = None;
            request_body.tool_config = None;
            if request_body.contents.len() >= entry.cached_message_count {
                request_body.contents.drain(0..entry.cached_message_count);
            }
            tracing::info!(
                "Using Gemini explicit context cache: id={}, cached messages count={}",
                entry.cache_id,
                entry.cached_message_count
            );
        }

        // --- Logging Block ---
        {
            if crate::log_utils::debug_dumps_enabled() {
                if let Ok(request_json) = serde_json::to_string_pretty(&request_body) {
                    let debug_dir = std::env::temp_dir().join("hobbes_debug_logs");
                    if std::fs::create_dir_all(&debug_dir).is_ok() {
                        let _ =
                            std::fs::write(debug_dir.join("gemini_request.json"), &request_json);
                    }
                }
            }
        }

        let url = self.build_model_endpoint(&model, "streamGenerateContent") + "?alt=sse";

        // Belt-and-braces guard (retries at most once): a mid-chat provider
        // switch can leave a `thoughtSignature` minted by a different
        // provider in history. Gemini rejects it with a 400 naming the
        // signature — strip every function-call signature and retry exactly
        // once. This never fires after stream data has been emitted, since
        // it only triggers on the pre-stream status check below.
        let mut signature_retry_used = false;
        let mut signature_fill_used = false;

        for attempt in 0..MAX_RETRIES {
            let response = match with_gemini_key(client.post(&url), &api_key)
                .json(&request_body)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    if attempt + 1 == MAX_RETRIES {
                        let _ = tx.send(StreamMessage::Error {
                            message: format!(
                                "Network error after {} attempts: {}",
                                MAX_RETRIES,
                                crate::log_utils::net_err(e)
                            ),
                        });
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    continue;
                }
            };

            if !response.status().is_success() {
                let status = response.status();
                let body_text = response.text().await.unwrap_or_default();

                // Only take this branch if the shared attempt loop actually has
                // another iteration to give us — never fall through to the end
                // of the loop silently. In the extremely unlikely case where
                // this is the last available attempt, skip straight to the
                // normal error-reporting path below instead.
                // A call with no signature at all (made under another
                // provider, or stripped by the retry below): fill in the
                // skip-validation value and try again, once.
                if !signature_fill_used
                    && attempt + 1 < MAX_RETRIES
                    && status.as_u16() == 400
                    && is_missing_thought_signature_error(&body_text)
                {
                    signature_fill_used = true;
                    tracing::warn!(
                        provider = "gemini",
                        model = %model,
                        "Gemini requires a thought signature on a function call that has none; marking those calls to skip validation and retrying once"
                    );
                    fill_missing_thought_signatures(&mut request_body.contents);
                    continue;
                }

                if !signature_retry_used
                    && attempt + 1 < MAX_RETRIES
                    && !is_missing_thought_signature_error(&body_text)
                    && crate::llm::is_gemini_thought_signature_error(status.as_u16(), &body_text)
                {
                    signature_retry_used = true;
                    tracing::warn!(
                        provider = "gemini",
                        model = %model,
                        "Gemini rejected a foreign thought signature (likely left over from a mid-chat provider switch); stripping signatures and retrying once"
                    );
                    strip_gemini_thought_signatures(&mut request_body.contents);
                    continue;
                }

                // Retry on server errors (5xx) if attempts remain — preview models often 500 transiently
                if status.is_server_error() && attempt + 1 < MAX_RETRIES {
                    tracing::warn!(
                        "Gemini API server error [{}] on attempt {}, retrying in {}s: {}",
                        status,
                        attempt + 1,
                        2u64.pow(attempt),
                        crate::log_utils::truncate_for_log(&body_text, crate::log_utils::LOG_BODY_MAX_CHARS)
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(2u64.pow(attempt))).await;
                    continue;
                }

                let msg = if let Ok(err) = serde_json::from_str::<GeminiErrorResponse>(&body_text) {
                    err.error.message
                } else {
                    body_text
                };
                let _ = tx.send(StreamMessage::Error {
                    message: format!("Gemini API Error [{}]: {}", status, msg),
                });
                return;
            }

            let mut stream = response.bytes_stream();
            let mut buffer = Vec::<u8>::new();
            let mut current_attempt_parts = Vec::<Part>::new();
            let mut malformed_call_detected = false;
            let mut unexpected_tool_call_detected = false;
            let mut tool_not_found_count: u32 = 0;
            let mut finish_reason: Option<String> = None;
            // Dedup guard: Gemini SSE sends cumulative candidate snapshots, so the same
            // functionCall can appear in multiple chunks. Track (name, args_hash) to
            // prevent duplicate execution.
            let mut emitted_tool_calls: std::collections::HashSet<(String, u64)> =
                std::collections::HashSet::new();

            // Buffer for usage data: Gemini emits usage_metadata on EVERY SSE chunk,
            // not just the final one. With thinking models, early chunks report thinking
            // tokens inside candidates_token_count; the final chunk correctly separates
            // them into thoughts_token_count, reducing the total. We hold the last-seen
            // usage and emit it once after the stream ends to avoid the "33 → 27" jitter.
            let mut pending_usage: Option<crate::components::shared::UsageData> = None;

            // State for tracking leaked <|channel>thought / <|channel>response tokens.
            // These can leak from Gemma models even through the Gemini API.
            let mut inside_channel_think = false;

            while let Some(item) = stream.next().await {
                match item {
                    Ok(bytes) => {
                        buffer.extend_from_slice(&bytes);
                        while let Some(i) = buffer.iter().position(|&b| b == b'\n') {
                            let line_bytes = buffer.drain(..=i).collect::<Vec<u8>>();
                            let line = String::from_utf8_lossy(&line_bytes);

                            // Check for Gemini-specific finish reasons that require retry
                            if line.contains("MALFORMED_FUNCTION_CALL") {
                                malformed_call_detected = true;
                                finish_reason = Some("MALFORMED_FUNCTION_CALL".to_string());
                                break;
                            }
                            if line.contains("UNEXPECTED_TOOL_CALL") {
                                unexpected_tool_call_detected = true;
                                finish_reason = Some("UNEXPECTED_TOOL_CALL".to_string());
                                break;
                            }
                            // Track SAFETY finish reason
                            if line.contains("\"SAFETY\"") && line.contains("finishReason") {
                                finish_reason = Some("SAFETY".to_string());
                            }

                            let events = self.parse_stream_chunk(&line);
                            for event in events {
                                match event {
                                    StreamEvent::Text { content } => {
                                        if !content.is_empty() {
                                            // Strip leaked <|channel>thought tokens before display
                                            let channel_segments =
                                                super::convert::strip_channel_tokens(
                                                    &content,
                                                    &mut inside_channel_think,
                                                );
                                            for (is_thinking, seg_text) in channel_segments {
                                                if is_thinking {
                                                    current_attempt_parts.push(Part::Text {
                                                        text: seg_text.clone(),
                                                        thought: Some(true),
                                                    });
                                                    let _ = tx.send(StreamMessage::Text {
                                                        content: String::new(),
                                                        thought_signature: None,
                                                        thought_summary: Some(seg_text),
                                                    });
                                                } else if !seg_text.is_empty() {
                                                    current_attempt_parts.push(Part::Text {
                                                        text: seg_text.clone(),
                                                        thought: None,
                                                    });
                                                    let _ = tx.send(StreamMessage::Text {
                                                        content: seg_text,
                                                        thought_signature: None,
                                                        thought_summary: None,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                    StreamEvent::Thinking { text, signature } => {
                                        current_attempt_parts.push(Part::Text {
                                            text: text.clone(),
                                            thought: Some(true),
                                        });
                                        let _ = tx.send(StreamMessage::Text {
                                            content: String::new(),
                                            thought_signature: signature,
                                            thought_summary: Some(text),
                                        });
                                    }
                                    StreamEvent::ToolCall {
                                        id: _,
                                        name: fc_name,
                                        server_name: _,
                                        arguments,
                                        signature,
                                    } => {
                                        // GAP 1: Diagnostic logging for thought_signature
                                        if signature.is_some() {
                                            tracing::debug!("Received function call '{}' with thought_signature", fc_name);
                                        } else {
                                            tracing::debug!("Received function call '{}' WITHOUT thought_signature field", fc_name);
                                        }

                                        // GAP 3: ALWAYS accumulate the function call into current_attempt_parts,
                                        // even if tool is not found. This is critical for grounding retries —
                                        // the model must see its own failed attempt for self-correction.
                                        current_attempt_parts.push(Part::FunctionCall {
                                            function_call: FunctionCallPart {
                                                name: fc_name.clone(),
                                                args: arguments.clone(),
                                            },
                                            thought_signature: signature.clone(),
                                        });

                                        // Original pattern: iterate all servers/tools, compare
                                        // get_prefixed_tool_name against the raw function call name.
                                        // On match, use the ORIGINAL server.name and tool.name.
                                        let mut found_tool = false;
                                        let mut matched_server = String::new();
                                        let mut matched_tool = String::new();

                                        if let Some(ref ctx) = mcp_context {
                                            'server_loop: for server in &ctx.servers {
                                                for tool in &server.tools {
                                                    let sanitized_tool_name = crate::gemini::convert::get_prefixed_tool_name(&server.name, &tool.name);
                                                    if sanitized_tool_name == fc_name {
                                                        matched_server = server.name.clone();
                                                        matched_tool = tool.name.to_string();
                                                        found_tool = true;
                                                        break 'server_loop;
                                                    }
                                                }
                                            }

                                            // Fallback for on-demand tools (e.g. from COMPOSIO_GET_APP_TOOLS).
                                            // These live in the MCP manager's dynamic cache, not the static snapshot.
                                            // Reverse-map: try each server's normalized prefix against fc_name.
                                            if !found_tool {
                                                for server in &ctx.servers {
                                                    // Build the prefix the same way get_prefixed_tool_name does:
                                                    // normalize_server_name → sanitize_function_name → append "_"
                                                    let server_prefix = format!("{}_",
                                                        crate::gemini::convert::sanitize_function_name(
                                                            crate::gemini::convert::normalize_server_name(&server.name)
                                                        )
                                                    );
                                                    if fc_name.starts_with(&server_prefix) {
                                                        matched_server = server.name.clone();
                                                        matched_tool = fc_name
                                                            [server_prefix.len()..]
                                                            .to_string();
                                                        found_tool = true;
                                                        tracing::info!(
                                                            "On-demand tool '{}' resolved via prefix match: server='{}', tool='{}'",
                                                            fc_name, matched_server, matched_tool
                                                        );
                                                        break;
                                                    }
                                                }
                                            }
                                        } else {
                                            // No context — use resolve_tool_call with None
                                            found_tool = true;
                                            let (s, t) = self.resolve_tool_call(&fc_name, &None);
                                            matched_server = s;
                                            matched_tool = t;
                                        }

                                        // Built-in tool names are unambiguous. Models sometimes
                                        // emit the bare name from instruction text (e.g.
                                        // "MCP_LOAD_SERVER_TOOLS") instead of the advertised
                                        // prefixed name ("hobbes-meta_MCP_LOAD_SERVER_TOOLS").
                                        // Route them straight to their virtual servers, same as
                                        // the OpenAI-compat connector does.
                                        if !found_tool {
                                            if fc_name.starts_with("HOBBES_") {
                                                matched_server =
                                                    crate::mcp::manager::HOBBES_CORE_SERVER.into();
                                                matched_tool = fc_name.clone();
                                                found_tool = true;
                                            } else if fc_name.starts_with("MCP_") {
                                                matched_server =
                                                    crate::mcp::manager::HOBBES_META_SERVER.into();
                                                matched_tool = fc_name.clone();
                                                found_tool = true;
                                            }
                                        }

                                        if found_tool {
                                            // Dedup: hash the arguments to create a fingerprint
                                            use std::hash::{Hash, Hasher};
                                            let mut hasher =
                                                std::collections::hash_map::DefaultHasher::new();
                                            arguments.to_string().hash(&mut hasher);
                                            let args_hash = hasher.finish();
                                            let dedup_key = (fc_name.clone(), args_hash);

                                            if emitted_tool_calls.contains(&dedup_key) {
                                                tracing::warn!(
                                                    "Duplicate tool call suppressed: '{}' (args_hash: {})",
                                                    fc_name, args_hash
                                                );
                                            } else {
                                                emitted_tool_calls.insert(dedup_key);
                                                let tool_call = ToolCall::new(
                                                    matched_server,
                                                    matched_tool,
                                                    arguments.clone(),
                                                    signature.clone(),
                                                    None,
                                                );
                                                let _ = tx.send(StreamMessage::ToolCall(Box::new(
                                                    tool_call,
                                                )));
                                            }
                                        } else {
                                            // Tool not found in mcp_context - send user-friendly error
                                            tool_not_found_count += 1;
                                            tracing::error!("LLM requested tool '{}' which was not found in the provided context (count: {}).", fc_name, tool_not_found_count);

                                            let tool_error_msg = if tool_not_found_count >= 2 {
                                                "[Hobbes encountered a persistent error ('TOOL_NOT_FOUND') after multiple retries. The model may be hallucinating a tool that does not exist.]".to_string()
                                            } else {
                                                format!(
                                                    "⚠️ **Tool Not Available: `{}`**\n\n\
                                                    Hobbes tried to use a tool that isn't currently loaded. This can happen if:\n\n\
                                                    • The MCP server providing this tool is not running\n\
                                                    • The tool requires authentication that hasn't been set up\n\
                                                    • The tool list needs to be refreshed\n\n\
                                                    Please check your MCP Integration settings.",
                                                    fc_name)
                                            };
                                            let _ = tx.send(StreamMessage::Text {
                                                content: tool_error_msg,
                                                thought_signature: None,
                                                thought_summary: None,
                                            });
                                        }
                                    }
                                    StreamEvent::Usage(usage) => {
                                        // Buffer — emit only the final authoritative values
                                        // after the stream completes (see pending_usage flush below).
                                        pending_usage =
                                            Some(crate::components::shared::UsageData {
                                                prompt_tokens: usage.prompt_tokens,
                                                completion_tokens: usage.completion_tokens,
                                                total_tokens: usage.total_tokens,
                                                cost: usage.cost,
                                                cached_content_tokens: usage.cached_content_tokens,
                                                cache_creation_tokens: None,
                                                thoughts_tokens: usage.thoughts_tokens,
                                            });
                                    }
                                    StreamEvent::Error { message } => {
                                        let _ = tx.send(StreamMessage::Error { message });
                                        break;
                                    }
                                    StreamEvent::Done => break,
                                }
                            }
                        }
                        if malformed_call_detected || unexpected_tool_call_detected {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(StreamMessage::Error {
                            message: format!("Stream error: {}", e),
                        });
                        break;
                    }
                }
            }

            // Emit the final canonical usage now that the stream has ended.
            // Flushing here rather than per-chunk avoids the "high → low" display
            // jitter caused by Gemini re-bucketing thinking tokens in the final chunk.
            if let Some(usage) = pending_usage.take() {
                let _ = tx.send(StreamMessage::Usage(usage));
            }

            // Specific Gemini retry/grounding logic
            if (malformed_call_detected || unexpected_tool_call_detected)
                && attempt + 1 < MAX_RETRIES
            {
                tracing::warn!("Retry triggered for Gemini (attempt {}).", attempt + 1);
                if !current_attempt_parts.is_empty() {
                    request_body.contents.push(Content {
                        role: "model".to_string(),
                        parts: current_attempt_parts,
                    });

                    let correction = if unexpected_tool_call_detected {
                        // Enumerate available tools from the request to ground the model's retry
                        let available_tools_str = if let Some(tools) = &request_body.tools {
                            let mut names = Vec::new();
                            for tool in tools {
                                for decl in &tool.function_declarations {
                                    if let Some(name) = decl.get("name").and_then(|n| n.as_str()) {
                                        names.push(format!("- {}", name));
                                    }
                                }
                            }
                            if names.is_empty() {
                                "No tools are currently available.".to_string()
                            } else {
                                format!("Available tools:\n{}", names.join("\n"))
                            }
                        } else {
                            "No tools context available.".to_string()
                        };

                        format!("[System Note]: The previous generation failed because you attempted to call a tool that is not in the `tools` list. \n\n{}\n\nPlease verify the `tools` list and try again. Do not hallucinate function names. If you cannot perform the action with available tools, explain why.", available_tools_str)
                    } else {
                        "[System Note]: The previous generation failed because the function call was malformed. Please ensure your tool call matches the defined schema exactly.".to_string()
                    };

                    request_body.contents.push(Content {
                        role: "user".to_string(),
                        parts: vec![Part::Text {
                            text: correction,
                            thought: None,
                        }],
                    });
                }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }

            // Retries exhausted for malformed/unexpected tool calls — send persistent error to user
            if malformed_call_detected || unexpected_tool_call_detected {
                tracing::error!(
                    "Stream error persisted after {} retries. Aborting.",
                    MAX_RETRIES
                );
                let _ = tx.send(StreamMessage::Text {
                    content: format!(
                        "[Hobbes encountered a persistent error ('{}') after multiple retries. The model may be hallucinating a tool that does not exist.]",
                        if unexpected_tool_call_detected { "UNEXPECTED_TOOL_CALL" } else { "MALFORMED_FUNCTION_CALL" }
                    ),
                    thought_signature: None,
                    thought_summary: None,
                });
                return;
            }

            // Handle safety filter stop reason
            if let Some(reason) = &finish_reason {
                if reason == "SAFETY" {
                    tracing::error!("Gemini generation stopped by safety filter.");
                    let _ = tx.send(StreamMessage::Text {
                        content: "[The response was blocked by the safety filter. Please try rephrasing your request.]".to_string(),
                        thought_signature: None,
                        thought_summary: None,
                    });
                    return;
                }
            }

            break;
        }
    }

    async fn summarize_conversation(
        &self,
        previous_summary: String,
        recent_messages: String,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>> {
        tracing::info!(model = %self.config.summary_model, "LLM: Summarizing conversation");

        let api_key = self.resolve_api_key().map_err(|e| {
            tracing::warn!("Skipping summarization: {}", e);
            e
        })?;
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .expect("Failed to build reqwest client");

        let full_prompt = format!(
            r#"
You are an AI assistant that refines a conversation summary.
You will be given a previous summary (which may be empty) and the most recent messages in a conversation.
Your primary task is to integrate the new information from the recent messages into the previous summary, updating and extending it.
Preserve existing information while incorporating new facts, entities, or user preferences.

Analyze the sentiment and mood of the user in the "Recent Messages".

Populate the JSON response with:
- "summary": A concise, updated summary of the entire conversation so far.
- "sentiment": A brief string describing the user's current mood (e.g., "curious and collaborative", "frustrated but focused").
- "current_task": A one-sentence description of the specific task or goal the user is CURRENTLY working on. This is the active goal anchor — critical for small-context models. Example: "Implementing a dynamic history cap in prompt_builder.rs". Leave empty if no clear active task.
- "entities": An object with:
  - "user_name": The user's name if mentioned.
  - "project_name": The active project or codebase name.
  - "key_topics": Main topics discussed (array of short strings).
  - "key_decisions": Important decisions made (array of short strings).
  - "active_profile": The active Composio profile name if mentioned.
  - "blockers": Current blockers or open issues (array of short strings).
- "tab_title": A 2-4 word topic for this chat's browser-tab-style label (e.g. "Fix login bug"). Empty string if unclear.
- "tab_emoji": A single emoji that specifically captures this chat's topic — reach for the most precise, least-generic match to the actual subject matter (a tool, domain, object, or action mentioned), not a default like 💬, 🤖, 📝, ✅, or 🚀. Vary your choice across different chats rather than reusing a small favorite set. Examples of specific picks: "🐛" for a bug hunt, "🧮" for a math problem, "🗺️" for trip planning, "🔐" for auth work, "🍞" for a baking recipe.

Previous Summary:
---
{}
---

Recent Messages:
---
{}
"#,
            previous_summary, recent_messages
        );

        // Structured output schema — enforced at the API level.
        // The model can ONLY return fields defined here.
        let summary_schema = serde_json::json!({
            "type": "OBJECT",
            "properties": {
                "summary": { "type": "STRING", "description": "Concise updated summary of the conversation" },
                "sentiment": { "type": "STRING", "description": "User's current mood" },
                "current_task": { "type": "STRING", "description": "One-sentence description of the specific task the user is currently working on. Leave empty if unclear." },
                "entities": {
                    "type": "OBJECT",
                    "properties": {
                        "user_name": { "type": "STRING", "description": "User's name if mentioned" },
                        "project_name": { "type": "STRING", "description": "Active project or codebase name" },
                        "key_topics": { "type": "ARRAY", "items": { "type": "STRING" }, "description": "Main topics discussed" },
                        "key_decisions": { "type": "ARRAY", "items": { "type": "STRING" }, "description": "Important decisions made" },
                        "active_profile": { "type": "STRING", "description": "Active Composio profile name" },
                        "blockers": { "type": "ARRAY", "items": { "type": "STRING" }, "description": "Current blockers or open issues" }
                    }
                },
                "tab_title": { "type": "STRING", "description": "2-4 word topic for this chat's tab label. Empty if unclear." },
                "tab_emoji": { "type": "STRING", "description": "A single emoji specifically representing this chat's topic — precise and varied, not a generic default like 💬/🤖/📝/✅/🚀" }
            },
            "required": ["summary", "sentiment", "entities"]
        });

        let request_body = GeminiRequest {
            contents: vec![Content {
                role: "user".to_string(),
                parts: vec![Part::Text {
                    text: full_prompt,
                    thought: None,
                }],
            }],
            tools: None,
            system_instruction: None,
            tool_config: None,
            generation_config: Some(GenerationConfig {
                thinking_config: self.summary_minimal_thinking_config(),
                response_mime_type: Some("application/json".to_string()),
                response_schema: Some(summary_schema),
            }),
            cached_content: None,
        };

        tracing::info!("Using summary model: {}", self.config.summary_model);
        let url =
            self.build_model_endpoint(&self.config.summary_model, "generateContent");

        let response = with_gemini_key(client.post(&url), &api_key)
            .json(&request_body)
            .send()
            .await
            .map_err(boxed_net_err)?;

        if !response.status().is_success() {
            let status = response.status();
            let body_text = response
                .text()
                .await
                .unwrap_or_else(|_| "Failed to read error body".to_string());
            if let Ok(error_response) = serde_json::from_str::<GeminiErrorResponse>(&body_text) {
                tracing::error!(
                    "Gemini API Error [{}]: {}",
                    status,
                    error_response.error.message
                );
            } else {
                tracing::error!("Gemini API Error [{}]: {}", status, crate::log_utils::truncate_for_log(&body_text, crate::log_utils::LOG_BODY_MAX_CHARS));
            }
            // Return a structured error instead of panicking or returning a generic reqwest::Error
            return Err(Box::new(std::io::Error::other(format!(
                "API request failed with status {}: {}",
                status, body_text
            ))) as Box<dyn std::error::Error + Send + Sync>);
        }

        let response_json: GeminiResponse = response
            .json()
            .await
            .map_err(boxed_net_err)?;

        if let Some(candidate) = response_json.candidates.first() {
            if let Some(part) = candidate.content.parts.first() {
                // The model's response is expected to be a JSON string.
                tracing::trace!("Raw LLM summary response: {} chars", part.text.len());

                // Whole text, fenced, or prose-wrapped JSON.
                if let Some(json_value) = super::extract_json_object(&part.text) {
                    return Ok(json_value);
                }

                // Truncated/unparseable: salvage the summary, never store
                // raw JSON as the summary.
                tracing::warn!("Failed to parse LLM response as JSON. Salvaging the summary text.");
                return Ok(super::summary_fallback_value(&part.text));
            }
        }

        Ok(serde_json::Value::Null)
    }

    async fn invalidate_session_cache(&self, session_id: &str) {
        let mut store = self.cache_store.lock().await;
        if let Some(entry) = store.invalidate(session_id) {
            if let Ok(api_key) = self.resolve_api_key() {
                let client = Client::new();
                let base_url = self.base_url.clone();
                let cache_id = entry.cache_id.clone();
                tokio::spawn(async move {
                    if let Err(e) = crate::llm::gemini_cache::api_delete_cache(
                        &client, &base_url, &api_key, &cache_id,
                    )
                    .await
                    {
                        tracing::warn!(
                            "Failed to delete Gemini cache {} upon invalidation: {}",
                            cache_id,
                            e
                        );
                    }
                });
            }
        }
    }

    async fn select_tools_for_toolkit(
        &self,
        request: &crate::mcp::tool_selection::ToolSelectionRequest,
    ) -> Result<crate::mcp::tool_selection::ToolSelectionResponse, String> {
        // Delegate to the inherent implementation (predates the trait method).
        GeminiConnector::select_tools_for_toolkit(self, request)
            .await
            .map_err(|e| e.to_string())
    }
}

fn unparse_json_response(text: &str) -> (String, Option<String>) {
    // Attempt to parse the text directly as JSON.
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(obj) = json.as_object() {
            // Check for common fields in the model's structured output
            let reply_text = obj
                .get("reply_text")
                .or_else(|| obj.get("content"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            let thought = obj
                .get("thought")
                .or_else(|| obj.get("thought_summary"))
                .or_else(|| obj.get("action_name"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            // If we found either a reply or a thought, consider it a successful unwrap
            if reply_text.is_some() || thought.is_some() {
                return (reply_text.unwrap_or_default(), thought);
            }
        }
    }

    // If not valid JSON or doesn't have the expected fields, return as-is
    (text.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Priced-model shorthand: the tests below assert on plain `f64` costs.
    fn calculate_cost(model: &str, usage: &UsageMetadata) -> f64 {
        super::calculate_cost(model, usage).expect("priced model")
    }
    use tokio::sync::mpsc;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn test_unparse_json_response() {
        // Test with reply_text and thought
        let text = r#"{"reply_text": "Hello world", "thought": "The user said hello"}"#;
        let (content, thought) = unparse_json_response(text);
        assert_eq!(content, "Hello world");
        assert_eq!(thought, Some("The user said hello".to_string()));

        // Test with content and action_name
        let text = r#"{"content": "Checking status", "action_name": "Checking system health"}"#;
        let (content, thought) = unparse_json_response(text);
        assert_eq!(content, "Checking status");
        assert_eq!(thought, Some("Checking system health".to_string()));

        // Test with invalid JSON
        let text = "Just some plain text";
        let (content, thought) = unparse_json_response(text);
        assert_eq!(content, "Just some plain text");
        assert!(thought.is_none());

        // Test with JSON but missing expected fields
        let text = r#"{"other_field": "some value"}"#;
        let (content, thought) = unparse_json_response(text);
        assert_eq!(content, text);
        assert!(thought.is_none());
    }

    #[tokio::test]
    async fn test_thinking_summary_parsing() {
        // Start a mock server
        let mock_server = MockServer::start().await;

        // Define the mock response body (SSE format)
        let thought_json = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [{
                        "text": "I am thinking about the user's request.",
                        "thought": true
                    }]
                }
            }]
        });

        let content_json = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [{
                        "text": "Here is the answer."
                    }]
                }
            }]
        });

        let response_body = format!("data: {}\n\ndata: {}\n\n", thought_json, content_json);

        // Configure the mock server
        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-pro:streamGenerateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_string(response_body))
            .mount(&mock_server)
            .await;

        // Configure GeminiConnector
        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-1.5-flash-latest".to_string(),
            thinking_enabled: true,
            thinking_level: "high".to_string(),
            thinking_budget: Some(1024),
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };

        let connector = GeminiConnector::new(config).with_base_url(mock_server.uri());

        // Create prompt data
        let prompt_data = LlmPrompt {
            system: None,
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages: vec![crate::llm::ChatMessage {
                role: crate::llm::ChatRole::User,
                content: vec![crate::llm::ContentBlock::Text {
                    text: "Hello".to_string(),
                }],
            }],
            tools: vec![],
        };

        // Create channel
        let (tx, mut rx) = mpsc::unbounded_channel();

        // Run generate_content_stream
        connector
            .generate_content_stream(prompt_data, tx, None, None)
            .await;

        // Verify results
        let mut thought_received = false;
        let mut content_received = false;

        while let Some(msg) = rx.recv().await {
            match msg {
                StreamMessage::Text {
                    content,
                    thought_summary,
                    ..
                } => {
                    if let Some(summary) = thought_summary {
                        assert_eq!(summary, "I am thinking about the user's request.");
                        thought_received = true;
                    }
                    if !content.is_empty() {
                        assert_eq!(content, "Here is the answer.");
                        content_received = true;
                    }
                }
                StreamMessage::Error { message } => {
                    panic!("Received error: {}", message);
                }
                _ => {}
            }
        }

        assert!(thought_received, "Did not receive thought summary");
        assert!(content_received, "Did not receive content");
    }

    #[tokio::test]
    async fn test_unexpected_tool_call_error_message() {
        let mock_server = MockServer::start().await;

        // Simulate a response with UNEXPECTED_TOOL_CALL finish reason and no content
        let response_json = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": []
                },
                "finishReason": "UNEXPECTED_TOOL_CALL"
            }]
        });

        let response_body = format!("data: {}\n\n", response_json);

        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-pro:streamGenerateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_string(response_body))
            .mount(&mock_server)
            .await;

        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-1.5-flash-latest".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };

        let connector = GeminiConnector::new(config).with_base_url(mock_server.uri());

        let prompt_data = LlmPrompt {
            system: None,
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages: vec![crate::llm::ChatMessage {
                role: crate::llm::ChatRole::User,
                content: vec![crate::llm::ContentBlock::Text {
                    text: "Use a tool".to_string(),
                }],
            }],
            tools: vec![],
        };

        let (tx, mut rx) = mpsc::unbounded_channel();
        connector
            .generate_content_stream(prompt_data, tx, None, None)
            .await;

        let mut received_error_guidance = false;
        while let Some(msg) = rx.recv().await {
            if let StreamMessage::Text { content, .. } = msg {
                if content.contains("[Hobbes encountered a persistent error")
                    && content.contains("UNEXPECTED_TOOL_CALL")
                {
                    received_error_guidance = true;
                }
            }
        }

        assert!(
            received_error_guidance,
            "Should receive persistent error message for UNEXPECTED_TOOL_CALL"
        );
    }

    #[tokio::test]
    async fn test_safety_filter_error_message() {
        let mock_server = MockServer::start().await;

        let response_json = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": []
                },
                "finishReason": "SAFETY"
            }]
        });

        let response_body = format!("data: {}\n\n", response_json);

        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-pro:streamGenerateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_string(response_body))
            .mount(&mock_server)
            .await;

        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-1.5-flash-latest".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };

        let connector = GeminiConnector::new(config).with_base_url(mock_server.uri());

        let prompt_data = LlmPrompt {
            system: None,
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages: vec![crate::llm::ChatMessage {
                role: crate::llm::ChatRole::User,
                content: vec![crate::llm::ContentBlock::Text {
                    text: "Test".to_string(),
                }],
            }],
            tools: vec![],
        };

        let (tx, mut rx) = mpsc::unbounded_channel();
        connector
            .generate_content_stream(prompt_data, tx, None, None)
            .await;

        let mut received_safety_message = false;
        while let Some(msg) = rx.recv().await {
            if let StreamMessage::Text { content, .. } = msg {
                if content.contains("safety filter") {
                    received_safety_message = true;
                }
            }
        }

        assert!(
            received_safety_message,
            "Should receive safety filter message"
        );
    }

    #[tokio::test]
    async fn test_tool_not_found_sends_user_message() {
        let mock_server = MockServer::start().await;

        // Response with a function call for a tool that won't be in the context
        let response_json = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [{
                        "functionCall": {
                            "name": "unknown_server_nonexistent_tool",
                            "args": {}
                        }
                    }]
                },
                "finishReason": "STOP"
            }]
        });

        let response_body = format!("data: {}\n\n", response_json);

        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-pro:streamGenerateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_string(response_body))
            .mount(&mock_server)
            .await;

        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-1.5-flash-latest".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };

        let connector = GeminiConnector::new(config).with_base_url(mock_server.uri());

        let prompt_data = LlmPrompt {
            system: None,
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages: vec![crate::llm::ChatMessage {
                role: crate::llm::ChatRole::User,
                content: vec![crate::llm::ContentBlock::Text {
                    text: "Use a tool".to_string(),
                }],
            }],
            tools: vec![],
        };

        // Pass an empty MCP context so the tool won't be found
        let mcp_context = Some(crate::mcp::manager::McpContext {
            servers: vec![],
            connected_toolkit_slugs: vec![],
        });

        let (tx, mut rx) = mpsc::unbounded_channel();
        connector
            .generate_content_stream(prompt_data, tx, mcp_context, None)
            .await;

        let mut received_tool_error = false;
        while let Some(msg) = rx.recv().await {
            if let StreamMessage::Text { content, .. } = msg {
                if content.contains("Tool Not Available")
                    && content.contains("unknown_server_nonexistent_tool")
                {
                    received_tool_error = true;
                }
            }
        }

        assert!(
            received_tool_error,
            "Should receive tool not available error with tool name"
        );
    }

    #[test]
    fn test_calculate_cost() {
        // Helper to make usage metadata
        let make_usage = |prompt: i32, candidates: i32| UsageMetadata {
            prompt_token_count: prompt,
            candidates_token_count: Some(candidates),
            total_token_count: prompt + candidates,
            thoughts_token_count: None,
            cached_content_token_count: None,
        };

        // Flash 2.5: $0.30/1M input, $2.50/1M output
        let usage = make_usage(1_000_000, 0);
        let cost = calculate_cost("gemini-2.5-flash", &usage);
        assert!(
            (cost - 0.30).abs() < 1e-6,
            "Gemini 2.5 Flash Input: Expected $0.30, got {}",
            cost
        );

        let usage = make_usage(0, 1_000_000);
        let cost = calculate_cost("gemini-2.5-flash", &usage);
        assert!(
            (cost - 2.50).abs() < 1e-6,
            "Gemini 2.5 Flash Output: Expected $2.50, got {}",
            cost
        );

        // Pro 2.5 <= 200k: $1.25/1M input, $10.00/1M output
        let usage = make_usage(100_000, 0);
        let cost = calculate_cost("gemini-2.5-pro", &usage);
        assert!(
            (cost - 0.125).abs() < 1e-6,
            "Gemini 2.5 Pro Input <=200k: Expected $0.125, got {}",
            cost
        );

        // Pro 2.5 > 200k: $2.50/1M input
        let usage = make_usage(1_000_000, 0);
        let cost = calculate_cost("gemini-2.5-pro", &usage);
        assert!(
            (cost - 2.50).abs() < 1e-6,
            "Gemini 2.5 Pro Input >200k: Expected $2.50, got {}",
            cost
        );

        // Flash 3.7/3.6 promo pricing is date-dependent; derive expected rates
        // from get_rates so this test holds on both sides of 2027-01-01.
        let (flash37_in, flash37_out) = GeminiModel::Gemini3_7Flash.get_rates(0).unwrap();
        let usage = make_usage(1_000_000, 0);
        let cost = calculate_cost("gemini-3.7-flash", &usage);
        assert!(
            (cost - flash37_in).abs() < 1e-6,
            "Gemini 3.7 Flash Input: Expected ${}, got {}",
            flash37_in,
            cost
        );
        let usage = make_usage(0, 1_000_000);
        let cost = calculate_cost("gemini-3.7-flash", &usage);
        assert!(
            (cost - flash37_out).abs() < 1e-6,
            "Gemini 3.7 Flash Output: Expected ${}, got {}",
            flash37_out,
            cost
        );

        // Cached tokens bill at 10% of the input rate
        let usage = UsageMetadata {
            prompt_token_count: 1_000_000,
            candidates_token_count: Some(0),
            total_token_count: 1_000_000,
            thoughts_token_count: None,
            cached_content_token_count: Some(1_000_000),
        };
        let cost = calculate_cost("gemini-3.7-flash", &usage);
        let expected = flash37_in * 0.10;
        assert!(
            (cost - expected).abs() < 1e-6,
            "Gemini 3.7 Flash Cached Input: Expected ${}, got {}",
            expected,
            cost
        );

        // Thinking tokens are billed at the output rate alongside candidates.
        let usage = UsageMetadata {
            prompt_token_count: 0,
            candidates_token_count: Some(400_000),
            total_token_count: 1_000_000,
            thoughts_token_count: Some(600_000),
            cached_content_token_count: None,
        };
        let cost = calculate_cost("gemini-2.5-flash", &usage);
        assert!(
            (cost - 2.50).abs() < 1e-6,
            "Thoughts + candidates should bill 1M output tokens at $2.50, got {}",
            cost
        );
    }

    #[test]
    fn test_calculate_cost_unknown_model_is_none() {
        // P-013: an unknown model reports no cost, never a guessed price.
        let usage = UsageMetadata {
            prompt_token_count: 1_000_000,
            candidates_token_count: Some(1_000),
            total_token_count: 1_001_000,
            thoughts_token_count: Some(1_000),
            cached_content_token_count: None,
        };
        assert_eq!(super::calculate_cost("unknown-model", &usage), None);
        assert_eq!(super::calculate_cost("gemini-4-krypton", &usage), None);
        // Free/unpriced models are known and report a zero cost.
        assert_eq!(super::calculate_cost("gemma-3-27b-it", &usage), Some(0.0));
        assert_eq!(super::calculate_cost("nano-banana", &usage), Some(0.0));
    }

    #[test]
    fn test_unknown_gemini_4_slug_not_misrouted() {
        for slug in ["gemini-4-flash", "gemini-4-pro", "gemini-4-krypton"] {
            let model = GeminiModel::from_slug(slug);
            assert_eq!(model, GeminiModel::Unknown(slug.to_string()));
            assert!(!model.supports_explicit_caching());
            assert!((model.cached_input_multiplier() - 0.05).abs() < 1e-12);
            assert_eq!(model.get_rates(0), None);
        }
        assert!(GeminiModel::Unknown("other-model".into()).supports_explicit_caching());
    }

    #[test]
    fn test_minimal_thinking_config() {
        let level = |m: GeminiModel| {
            let tc = m.minimal_thinking_config().expect("thinking model");
            assert_eq!(tc.include_thoughts, Some(false));
            assert_eq!(tc.thinking_budget, None);
            tc.thinking_level.unwrap()
        };
        assert_eq!(level(GeminiModel::Gemini3_6Flash), "minimal");
        assert_eq!(level(GeminiModel::Gemini3_5FlashLite), "minimal");
        for m in [
            GeminiModel::Gemini3_8Flash,
            GeminiModel::Gemini3_7Flash,
            GeminiModel::Gemini4Hydrogen,
            GeminiModel::Gemini4Neon,
            GeminiModel::Gemini4Carbon,
            GeminiModel::Gemini4Argon,
            GeminiModel::Gemini3_1ProPreview,
        ] {
            assert_eq!(level(m), "low");
        }
        for m in [GeminiModel::Gemini2_5Flash, GeminiModel::Gemini2_5Pro, GeminiModel::Gemma3] {
            assert!(m.minimal_thinking_config().is_none());
        }
    }

    #[test]
    fn test_enabled_thinking_config_level_fallback() {
        let tc = GeminiModel::Gemini4Hydrogen.enabled_thinking_config("xhigh", None).unwrap();
        assert_eq!(tc.thinking_level.as_deref(), Some("xhigh"));
        assert_eq!(tc.include_thoughts, Some(true));
        let tc = GeminiModel::Gemini4Carbon.enabled_thinking_config("xhigh", None).unwrap();
        assert_eq!(tc.thinking_level.as_deref(), Some("high"));
        let tc = GeminiModel::Gemini2_5Flash.enabled_thinking_config("high", Some(2048)).unwrap();
        assert_eq!(tc.thinking_level, None);
        assert_eq!(tc.thinking_budget, Some(2048));
        assert!(GeminiModel::Gemma3.enabled_thinking_config("high", None).is_none());
    }

    #[test]
    fn test_promo_rates_date_boundary() {
        let last_promo_day = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let first_standard_day = chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();

        for model in [
            GeminiModel::Gemini3_8Flash,
            GeminiModel::Gemini3_7Flash,
            GeminiModel::Gemini3_6Flash,
        ] {
            assert_eq!(
                model.get_rates_at(0, last_promo_day).unwrap(),
                (0.75, 3.75),
                "{:?} should carry intro pricing through 2026-12-31",
                model
            );
            assert_eq!(
                model.get_rates_at(0, first_standard_day).unwrap(),
                (1.50, 7.50),
                "{:?} should return standard pricing from 2027-01-01",
                model
            );
        }

        // Non-promo models are date-independent
        assert_eq!(
            GeminiModel::Gemini3_5Flash.get_rates_at(0, last_promo_day).unwrap(),
            GeminiModel::Gemini3_5Flash.get_rates_at(0, first_standard_day).unwrap(),
        );
    }

    #[test]
    fn test_parse_usage_metadata() {
        let json = r#"{
            "candidates": [],
            "usageMetadata": {
                "promptTokenCount": 100,
                "candidatesTokenCount": 50,
                "totalTokenCount": 150,
                "thoughtsTokenCount": 20
            }
        }"#;

        let response: GeminiResponse =
            serde_json::from_str(json).expect("Failed to parse GeminiResponse with usageMetadata");
        assert!(response.usage_metadata.is_some());
        let usage = response.usage_metadata.unwrap();
        assert_eq!(usage.prompt_token_count, 100);
        assert_eq!(usage.candidates_token_count, Some(50));
        assert_eq!(usage.total_token_count, 150);
        assert_eq!(usage.thoughts_token_count, Some(20));
    }

    #[test]
    fn test_supports_thinking() {
        assert!(GeminiModel::Gemini4Neon.supports_thinking());
        assert!(GeminiModel::Gemini4Hydrogen.supports_thinking());
        assert!(GeminiModel::Gemini3_8Flash.supports_thinking());
        assert!(GeminiModel::Gemini3_5Flash.supports_thinking());
        assert!(GeminiModel::Gemini3_1ProPreview.supports_thinking());
        assert!(GeminiModel::Gemini3_1FlashLite.supports_thinking());
        assert!(GeminiModel::Gemini3_0FlashPreview.supports_thinking());
        assert!(GeminiModel::Gemini2_5Pro.supports_thinking());
        assert!(GeminiModel::Gemini2_5Flash.supports_thinking());
        assert!(!GeminiModel::Gemma3.supports_thinking());
        assert!(!GeminiModel::Unknown("x".into()).supports_thinking());
    }

    #[test]
    fn test_thinking_config_style() {
        use ThinkingConfigStyle::*;
        assert_eq!(GeminiModel::Gemini3_1ProPreview.thinking_config_style(), LevelPro);
        assert_eq!(GeminiModel::Gemini3_1FlashLite.thinking_config_style(), LevelFlash);
        assert_eq!(GeminiModel::Gemini3_0FlashPreview.thinking_config_style(), LevelFlash);
        assert_eq!(GeminiModel::Gemini2_5Flash.thinking_config_style(), Budget);
        assert_eq!(GeminiModel::Gemma3.thinking_config_style(), None);
    }

    #[test]
    fn test_valid_thinking_levels() {
        assert_eq!(
            GeminiModel::Gemini3_1ProPreview.valid_thinking_levels(),
            &["low", "medium", "high"]
        );
        assert_eq!(
            GeminiModel::Gemini3_0FlashPreview.valid_thinking_levels(),
            &["minimal", "low", "medium", "high"]
        );
        assert_eq!(
            GeminiModel::Gemini3_1FlashLite.valid_thinking_levels(),
            &["minimal", "low", "medium", "high"]
        );
        assert!(GeminiModel::Gemini2_5Flash.valid_thinking_levels().is_empty());
        assert!(GeminiModel::Gemma3.valid_thinking_levels().is_empty());
    }

    #[test]
    fn test_from_slug_versioned_models() {
        assert_eq!(
            GeminiModel::from_slug("gemini-3.1-pro-preview"),
            GeminiModel::Gemini3_1ProPreview
        );
        assert_eq!(
            GeminiModel::from_slug("gemini-3.1-flash-lite"),
            GeminiModel::Gemini3_1FlashLite
        );
        assert_eq!(
            GeminiModel::from_slug("gemini-3-flash-preview"),
            GeminiModel::Gemini3_0FlashPreview
        );

        // Flash versioned
        let flash = GeminiModel::from_slug("gemini-3.0-flash-preview-01-21");
        assert_eq!(flash, GeminiModel::Gemini3_0FlashPreview);
        assert_eq!(flash.thinking_config_style(), ThinkingConfigStyle::LevelFlash);

        // 2.5: flash-lite is not swallowed by the flash prefix
        assert_eq!(GeminiModel::from_slug("gemini-2.5-flash-lite"), GeminiModel::Gemini2_5FlashLite);
        assert_eq!(GeminiModel::from_slug("gemini-2.5-flash"), GeminiModel::Gemini2_5Flash);
        assert_eq!(GeminiModel::from_slug("gemini-2.5-pro-preview-tts"), GeminiModel::Gemini2_5Pro);

        // An id with no entry falls back by family name.
        let pro_unknown = GeminiModel::from_slug("some-new-pro-model");
        assert_eq!(pro_unknown, GeminiModel::Gemini3_1ProPreview);
        assert_eq!(GeminiModel::from_slug("some-new-flash-model"), GeminiModel::Gemini3_8Flash);

        // Gemini 3.5 Flash slugs
        assert_eq!(GeminiModel::from_slug("gemini-3.5-flash"), GeminiModel::Gemini3_5Flash);
        assert_eq!(
            GeminiModel::from_slug("gemini-3.5-flash-preview"),
            GeminiModel::Gemini3_5Flash
        );
    }

    #[test]
    fn shut_down_models_resolve_to_unknown_with_a_readable_label() {
        for slug in [
            "gemini-2.0-flash",
            "gemini-2.0-flash-lite-001",
            "gemini-2.0-flash-thinking-exp-01-21",
            "gemini-1.5-flash-latest",
            "gemini-1.5-pro",
            "gemini-3-pro-preview",
            "models/gemini-3.0-pro-preview-02-05",
            "gemini-3.1-flash-lite-preview",
            "gemini-2.5-computer-use-preview-10-2025",
            "gemini-2.5-flash-preview-09-2025",
            "gemini-2.5-pro-preview-06-05",
        ] {
            let bare = slug.trim_start_matches("models/");
            assert_eq!(GeminiModel::from_slug(slug), GeminiModel::Unknown(bare.to_string()), "{slug}");
        }
        let old = GeminiModel::from_slug("gemini-2.0-flash");
        assert_eq!(old.display_name(), "Gemini 2.0 Flash");
        assert_eq!(old.canonical_slug(), "gemini-2.0-flash");
        assert!(!old.supports_thinking());
        // The live ids next to them are untouched.
        assert_eq!(GeminiModel::from_slug("gemini-2.5-pro"), GeminiModel::Gemini2_5Pro);
        assert_eq!(GeminiModel::from_slug("gemini-2.5-flash-lite"), GeminiModel::Gemini2_5FlashLite);
        assert_eq!(GeminiModel::from_slug("gemini-3-flash-preview"), GeminiModel::Gemini3_0FlashPreview);
    }

    #[test]
    fn test_gemini_4_neon_and_hydrogen() {
        for (slug, model, name, rates) in [
            ("gemini-4-neon", GeminiModel::Gemini4Neon, "Gemini 4 Neon", (3.00, 15.00)),
            ("gemini-4-hydrogen", GeminiModel::Gemini4Hydrogen, "Gemini 4 Hydrogen", (1.50, 7.50)),
        ] {
            assert_eq!(GeminiModel::from_slug(slug), model);
            assert_eq!(GeminiModel::from_slug(&format!("models/{slug}")), model);
            assert_eq!(model.canonical_slug(), slug);
            assert_eq!(model.display_name(), name);
            assert_eq!(model.context_window_tokens(), 1_000_000);
            assert_eq!(model.thinking_config_style(), ThinkingConfigStyle::LevelPro);
            assert_eq!(model.valid_thinking_levels(), &["low", "medium", "high", "xhigh"]);
            // Implicit caching only; cached input is 5% of the input rate.
            assert!(!model.supports_explicit_caching());
            assert_eq!(model.cached_input_multiplier(), 0.05);
            // Flat pricing: no intro period, no >200K tier.
            for day in [(2026, 11, 20), (2027, 1, 1)] {
                let day = chrono::NaiveDate::from_ymd_opt(day.0, day.1, day.2).unwrap();
                assert_eq!(model.get_rates_at(0, day).unwrap(), rates);
                assert_eq!(model.get_rates_at(500_000, day).unwrap(), rates);
            }
        }
    }

    #[test]
    fn test_gemini_helium() {
        let model = GeminiModel::GeminiHelium;
        assert_eq!(GeminiModel::from_slug("gemini-helium"), model);
        assert_eq!(GeminiModel::from_slug("models/gemini-helium"), model);
        assert_eq!(model.canonical_slug(), "gemini-helium");
        assert_eq!(model.display_name(), "Gemini Helium");
        assert_eq!(model.context_window_tokens(), 1_000_000);
        assert_eq!(model.thinking_config_style(), ThinkingConfigStyle::LevelHelium);
        assert_eq!(
            model.valid_thinking_levels(),
            &["minimal", "low", "medium", "high", "xhigh"]
        );
        assert!(!model.supports_explicit_caching());
        assert_eq!(model.cached_input_multiplier(), 0.05);
        for day in [(2026, 12, 18), (2027, 1, 1)] {
            let day = chrono::NaiveDate::from_ymd_opt(day.0, day.1, day.2).unwrap();
            assert_eq!(model.get_rates_at(0, day).unwrap(), (1.50, 7.50));
            assert_eq!(model.get_rates_at(500_000, day).unwrap(), (1.50, 7.50));
        }
        let tc = model.enabled_thinking_config("xhigh", None).unwrap();
        assert_eq!(tc.thinking_level.as_deref(), Some("xhigh"));
        let tc = model.enabled_thinking_config("bogus", None).unwrap();
        assert_eq!(tc.thinking_level.as_deref(), Some("high"));
        let tc = model.minimal_thinking_config().unwrap();
        assert_eq!(tc.thinking_level.as_deref(), Some("minimal"));
        assert_eq!(tc.include_thoughts, Some(false));
    }

    #[test]
    fn test_from_slug_gemini_3_8_flash() {
        // Exact slug, and prefixed variants, resolve to the new model —
        // and are not swallowed by the shorter "gemini-3." prefix checks
        // that run after it in from_slug's match arm.
        assert_eq!(
            GeminiModel::from_slug("gemini-3.8-flash"),
            GeminiModel::Gemini3_8Flash
        );
        assert_eq!(
            GeminiModel::from_slug("models/gemini-3.8-flash"),
            GeminiModel::Gemini3_8Flash
        );
        assert_eq!(
            GeminiModel::from_slug("gemini-3.8-flash-preview"),
            GeminiModel::Gemini3_8Flash
        );

        // 3.7 Flash must still resolve correctly and not be shadowed by the
        // new 3.8 arm (ordering discipline).
        assert_eq!(
            GeminiModel::from_slug("gemini-3.7-flash"),
            GeminiModel::Gemini3_7Flash
        );

        let model = GeminiModel::Gemini3_8Flash;
        assert_eq!(model.canonical_slug(), "gemini-3.8-flash");
        assert_eq!(model.display_name(), "Gemini 3.8 Flash");
        assert_eq!(model.context_window_tokens(), 1_000_000);
        assert!(model.supports_thinking());
        assert_eq!(
            model.thinking_config_style(),
            ThinkingConfigStyle::LevelFlash
        );
        assert_eq!(
            model.valid_thinking_levels(),
            &["minimal", "low", "medium", "high"]
        );

        // Unrecognized "flash" slugs now fall back to the newest generation.
        assert_eq!(
            GeminiModel::from_slug("some-new-flash-model"),
            GeminiModel::Gemini3_8Flash
        );
    }

    #[test]
    fn test_gemini_3_8_flash_pricing() {
        // Introductory pricing matches 3.7/3.6 Flash: $0.75/$3.75 through
        // 2026-12-31, then $1.50/$7.50 from 2027-01-01.
        let last_promo_day = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let first_standard_day = chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();

        assert_eq!(
            GeminiModel::Gemini3_8Flash.get_rates_at(0, last_promo_day).unwrap(),
            (0.75, 3.75)
        );
        assert_eq!(
            GeminiModel::Gemini3_8Flash.get_rates_at(0, first_standard_day).unwrap(),
            (1.50, 7.50)
        );

        let usage = UsageMetadata {
            prompt_token_count: 1_000_000,
            candidates_token_count: Some(0),
            total_token_count: 1_000_000,
            thoughts_token_count: None,
            cached_content_token_count: None,
        };
        let cost = calculate_cost("gemini-3.8-flash", &usage);
        let (expected_in, _) = GeminiModel::Gemini3_8Flash.get_rates(0).unwrap();
        assert!(
            (cost - expected_in).abs() < 1e-6,
            "Gemini 3.8 Flash Input: Expected ${}, got {}",
            expected_in,
            cost
        );
    }

    #[test]
    fn test_gemini_4_argon_model() {
        assert_eq!(
            GeminiModel::from_slug("gemini-4-argon"),
            GeminiModel::Gemini4Argon
        );
        assert_eq!(
            GeminiModel::from_slug("models/gemini-4-argon"),
            GeminiModel::Gemini4Argon
        );

        let model = GeminiModel::Gemini4Argon;
        assert_eq!(model.canonical_slug(), "gemini-4-argon");
        assert_eq!(model.display_name(), "Gemini 4 Argon");
        assert_eq!(model.context_window_tokens(), 1_000_000);
        assert_eq!(model.thinking_config_style(), ThinkingConfigStyle::LevelPro);
        assert_eq!(model.valid_thinking_levels(), &["low", "medium", "high"]);
        // Implicit caching only; explicit cachedContents is unsupported.
        assert!(!model.supports_explicit_caching());
        assert!(GeminiModel::Gemini3_8Flash.supports_explicit_caching());
    }

    #[test]
    fn test_gemini_4_carbon_model() {
        for slug in ["gemini-4-carbon", "models/gemini-4-carbon"] {
            assert_eq!(GeminiModel::from_slug(slug), GeminiModel::Gemini4Carbon);
        }
        // Carbon and Argon stay distinct.
        assert_eq!(GeminiModel::from_slug("gemini-4-argon"), GeminiModel::Gemini4Argon);
        let model = GeminiModel::Gemini4Carbon;
        assert_eq!(model.canonical_slug(), "gemini-4-carbon");
        assert_eq!(model.display_name(), "Gemini 4 Carbon");
        assert_eq!(model.context_window_tokens(), 1_000_000);
        assert!(matches!(model.thinking_config_style(), ThinkingConfigStyle::LevelPro));
        // Implicit caching only; cached input is 5% of the input rate.
        assert!(!model.supports_explicit_caching());
        assert_eq!(model.cached_input_multiplier(), 0.05);
        // Intro pricing through 2026-11-30, doubling on 2026-12-01; no >200K tier.
        let last_promo_day = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let first_standard_day = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        assert_eq!(model.get_rates_at(0, last_promo_day).unwrap(), (2.00, 10.00));
        assert_eq!(model.get_rates_at(500_000, last_promo_day).unwrap(), (2.00, 10.00));
        assert_eq!(model.get_rates_at(0, first_standard_day).unwrap(), (4.00, 20.00));
    }

    #[test]
    fn test_gemini_4_argon_pricing() {
        // Intro $2.00/$10.00 through 2026-11-30, then $4.00/$20.00 from
        // 2026-12-01. No prompt-length tier.
        let last_promo_day = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let first_standard_day = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let model = GeminiModel::Gemini4Argon;

        assert_eq!(model.get_rates_at(0, last_promo_day).unwrap(), (2.00, 10.00));
        assert_eq!(model.get_rates_at(500_000, last_promo_day).unwrap(), (2.00, 10.00));
        assert_eq!(model.get_rates_at(0, first_standard_day).unwrap(), (4.00, 20.00));

        // Cached input is 5% of input: $0.10 intro, $0.20 standard.
        let (input_rate, _) = model.get_rates_at(0, last_promo_day).unwrap();
        assert!((input_rate * model.cached_input_multiplier() - 0.10).abs() < 1e-9);
        let (input_rate, _) = model.get_rates_at(0, first_standard_day).unwrap();
        assert!((input_rate * model.cached_input_multiplier() - 0.20).abs() < 1e-9);

        let usage = UsageMetadata {
            prompt_token_count: 1_000_000,
            candidates_token_count: Some(1_000_000),
            total_token_count: 2_000_000,
            thoughts_token_count: None,
            cached_content_token_count: Some(500_000),
        };
        let cost = calculate_cost("gemini-4-argon", &usage);
        let (in_rate, out_rate) = model.get_rates(0).unwrap();
        let expected = 0.5 * in_rate + 0.5 * in_rate * 0.05 + out_rate;
        assert!(
            (cost - expected).abs() < 1e-6,
            "Gemini 4 Argon: Expected ${}, got {}",
            expected,
            cost
        );
    }

    #[test]
    fn test_gemini_3_1_pro_context_length_tiering() {
        // Gemini 3.1 Pro: $2.00/$12.00 <= 200K tokens, $4.00/$18.00 above.
        assert_eq!(
            GeminiModel::Gemini3_1ProPreview.get_rates(200_000).unwrap(),
            (2.00, 12.00)
        );
        assert_eq!(
            GeminiModel::Gemini3_1ProPreview.get_rates(200_001).unwrap(),
            (4.00, 18.00)
        );
    }

    #[test]
    fn test_gemini_3_1_flash_lite_pricing() {
        assert_eq!(
            GeminiModel::Gemini3_1FlashLite.get_rates(0).unwrap(),
            (0.25, 1.50)
        );
    }

    #[test]
    fn test_canonical_slug_round_trip() {
        // Ensure canonical slugs resolve back to the correct model
        let models = [
            GeminiModel::Gemini4Carbon,
            GeminiModel::Gemini4Neon,
            GeminiModel::Gemini4Hydrogen,
            GeminiModel::Gemini4Argon,
            GeminiModel::GeminiHelium,
            GeminiModel::Gemini3_8Flash,
            GeminiModel::Gemini3_7Flash,
            GeminiModel::Gemini3_6Flash,
            GeminiModel::Gemini3_5Flash,
            GeminiModel::Gemini3_5FlashLite,
            GeminiModel::Gemini3_1ProPreview,
            GeminiModel::Gemini3_1FlashLite,
            GeminiModel::Gemini3_0FlashPreview,
            GeminiModel::Gemini2_5Pro,
            GeminiModel::Gemini2_5Flash,
            GeminiModel::Gemini2_5FlashLite,
        ];
        for model in &models {
            let slug = model.canonical_slug();
            let resolved = GeminiModel::from_slug(slug);
            assert_eq!(
                &resolved, model,
                "canonical_slug '{}' did not round-trip for {:?}",
                slug, model
            );
        }
    }

    #[test]
    fn test_build_model_endpoint_format() {
        use crate::settings::GeminiConfig;
        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-3-flash-preview".to_string(),
            summary_model: "gemini-2.5-flash".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };
        let connector = GeminiConnector::new(config);
        let url = connector.build_model_endpoint("gemini-3-pro-preview", "generateContent");
        assert_eq!(
            url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-3-pro-preview:generateContent",
            "URL must carry model path and no query string"
        );
        assert!(!url.contains("key"), "API key must not be in the URL: {}", url);
    }

    #[test]
    fn gemini_api_key_goes_in_header_not_url() {
        let client = reqwest::Client::new();
        let url = "https://generativelanguage.googleapis.com/v1beta/models/m:streamGenerateContent?alt=sse";
        let req = with_gemini_key(client.post(url), "AIzaTESTKEY")
            .build()
            .expect("request builds");
        assert_eq!(
            req.headers().get(GEMINI_API_KEY_HEADER).and_then(|v| v.to_str().ok()),
            Some("AIzaTESTKEY")
        );
        assert!(req.headers().get(GEMINI_API_KEY_HEADER).unwrap().is_sensitive());
        assert!(!req.url().as_str().contains("AIzaTESTKEY"));
        assert_eq!(req.url().query(), Some("alt=sse"));
    }

    #[test]
    fn test_api_version() {
        // All known models currently use v1beta
        assert_eq!(GeminiModel::Gemini4Neon.api_version(), "v1beta");
        assert_eq!(GeminiModel::Gemini2_5Flash.api_version(), "v1beta");
    }

    // ── Foreign thought-signature guard ──────────────────────────────────

    #[test]
    fn detects_gemini_thought_signature_error() {
        let body = r#"{"error":{"code":400,"message":"Invalid thought signature provided. The thought_signature field does not match the model that produced it.","status":"INVALID_ARGUMENT"}}"#;
        assert!(crate::llm::is_gemini_thought_signature_error(400, body));

        let body2 = r#"{"error":{"code":400,"message":"Corrupted thought signature provided. Unable to submit request because it has a thought_signature field that is invalid.","status":"INVALID_ARGUMENT"}}"#;
        assert!(crate::llm::is_gemini_thought_signature_error(400, body2));

        // Case-insensitive.
        let body_upper = r#"{"error":{"message":"THOUGHT SIGNATURE is invalid or expired","status":"INVALID_ARGUMENT"}}"#;
        assert!(crate::llm::is_gemini_thought_signature_error(
            400, body_upper
        ));
    }

    #[test]
    fn does_not_detect_unrelated_gemini_400() {
        // Malformed schema / bad request unrelated to signatures.
        let body = r#"{"error":{"code":400,"message":"Invalid JSON payload received. Unknown name \"foo\".","status":"INVALID_ARGUMENT"}}"#;
        assert!(!crate::llm::is_gemini_thought_signature_error(400, body));
    }

    #[test]
    fn does_not_detect_gemini_429() {
        let body = r#"{"error":{"code":429,"message":"Resource has been exhausted (e.g. check quota).","status":"RESOURCE_EXHAUSTED"}}"#;
        assert!(!crate::llm::is_gemini_thought_signature_error(429, body));
    }

    #[test]
    fn missing_signatures_are_filled_and_real_ones_kept() {
        let call = |sig: Option<&str>| Part::FunctionCall {
            function_call: FunctionCallPart {
                name: "search".to_string(),
                args: serde_json::json!({}),
            },
            thought_signature: sig.map(str::to_string),
        };
        let mut contents = vec![Content {
            role: "model".to_string(),
            parts: vec![call(None), call(Some("")), call(Some("real-sig"))],
        }];
        fill_missing_thought_signatures(&mut contents);
        let sigs: Vec<Option<String>> = contents[0]
            .parts
            .iter()
            .map(|p| match p {
                Part::FunctionCall { thought_signature, .. } => thought_signature.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(
            sigs,
            [
                Some(SKIP_SIGNATURE_VALIDATION.to_string()),
                Some(SKIP_SIGNATURE_VALIDATION.to_string()),
                Some("real-sig".to_string()),
            ]
        );

        let body = r#"{"error":{"code":400,"message":"Function call is missing a thought_signature in functionCall parts. This is required for tools to work correctly","status":"INVALID_ARGUMENT"}}"#;
        assert!(is_missing_thought_signature_error(body));
        assert!(!is_missing_thought_signature_error("Invalid thought signature provided."));
    }

    #[test]
    fn strip_gemini_thought_signatures_clears_function_call_only() {
        let mut contents = vec![Content {
            role: "model".to_string(),
            parts: vec![
                Part::Text {
                    text: "thinking...".to_string(),
                    thought: Some(true),
                },
                Part::FunctionCall {
                    function_call: FunctionCallPart {
                        name: "search".to_string(),
                        args: serde_json::json!({"q": "x"}),
                    },
                    thought_signature: Some("claude-minted-sig".to_string()),
                },
            ],
        }];

        strip_gemini_thought_signatures(&mut contents);

        match &contents[0].parts[1] {
            Part::FunctionCall {
                thought_signature,
                function_call,
            } => {
                assert!(thought_signature.is_none());
                assert_eq!(function_call.name, "search"); // other fields untouched
            }
            other => panic!("expected FunctionCall, got {:?}", other),
        }
        // Text/thought part is untouched (Gemini has no signature field there).
        match &contents[0].parts[0] {
            Part::Text { thought, .. } => assert_eq!(*thought, Some(true)),
            other => panic!("expected Text, got {:?}", other),
        }
    }

    #[test]
    fn stripped_function_call_serializes_without_thought_signature_key() {
        let mut contents = vec![Content {
            role: "model".to_string(),
            parts: vec![Part::FunctionCall {
                function_call: FunctionCallPart {
                    name: "search".to_string(),
                    args: serde_json::json!({"q": "x"}),
                },
                thought_signature: Some("foreign-sig".to_string()),
            }],
        }];
        strip_gemini_thought_signatures(&mut contents);

        let serialized = serde_json::to_string(&contents).unwrap();
        assert!(
            !serialized.contains("thoughtSignature"),
            "no thoughtSignature key should remain: {}",
            serialized
        );
        assert!(serialized.contains("\"search\""));
    }

    #[test]
    fn shared_strip_thought_signatures_also_clears_gemini_tool_call_via_native_request() {
        // Belt-and-braces: the generic ChatMessage-level stripper (shared with
        // Claude) is equally valid input to Gemini's `to_native_request` — a
        // cleared `ContentBlock::ToolCall.signature` must serialize with no
        // `thoughtSignature` key.
        let mut messages = vec![crate::llm::ChatMessage {
            role: crate::llm::ChatRole::Assistant,
            content: vec![crate::llm::ContentBlock::ToolCall {
                id: "call_1".to_string(),
                name: "search".to_string(),
                arguments: serde_json::json!({"q": "x"}),
                signature: Some("foreign-sig".to_string()),
            }],
        }];
        crate::llm::strip_thought_signatures(&mut messages);

        let prompt = LlmPrompt {
            system: None,
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages,
            tools: vec![],
        };
        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-2.5-flash".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };
        let connector = GeminiConnector::new(config);
        let native = connector.to_native_request(&prompt, true);
        let serialized = serde_json::to_string(&native).unwrap();
        assert!(!serialized.contains("thoughtSignature"), "{}", serialized);
    }

    #[test]
    fn over_128_tools_withholds_composio_first_and_tells_the_model() {
        let tool = |server: &str, name: String| crate::llm::ToolDefinition {
            name,
            server_name: server.to_string(),
            description: String::new(),
            parameters: serde_json::json!({"type": "object", "properties": {}}),
        };
        let mut tools: Vec<_> = (0..130)
            .map(|i| tool("composio-native:p1", format!("GOOGLEDRIVE_T{i:03}")))
            .collect();
        tools.push(tool("playwright", "navigate".into()));
        let prompt = LlmPrompt {
            system: Some("persona".into()),
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages: vec![],
            tools,
        };
        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-2.5-flash".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };
        let native = GeminiConnector::new(config).to_native_request(&prompt, true);
        let decls = native["tools"][0]["function_declarations"].as_array().unwrap();
        assert_eq!(decls.len(), 128);
        assert!(decls.iter().any(|d| d["name"] == "playwright_navigate"));
        let system = native["system_instruction"]["parts"][0]["text"].as_str().unwrap();
        assert!(system.starts_with("persona"));
        assert!(system.contains("<TOOLS_WITHHELD>") && system.contains("3 of 131"), "{system}");
    }

    #[tokio::test]
    async fn retries_once_after_stripping_foreign_thought_signature() {
        let mock_server = MockServer::start().await;

        // First attempt: Gemini rejects the foreign `thoughtSignature` left
        // over from a mid-chat provider switch.
        let error_body = serde_json::json!({
            "error": {
                "code": 400,
                "message": "Invalid thought signature provided. The thought_signature field does not match the model that produced it.",
                "status": "INVALID_ARGUMENT"
            }
        });
        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-pro:streamGenerateContent"))
            .respond_with(ResponseTemplate::new(400).set_body_json(&error_body))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        // Second attempt (after stripping): succeeds normally.
        let content_json = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [{ "text": "Recovered after stripping the signature." }]
                }
            }]
        });
        let response_body = format!("data: {}\n\n", content_json);
        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-pro:streamGenerateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_string(response_body))
            .mount(&mock_server)
            .await;

        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-1.5-flash-latest".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };
        let connector = GeminiConnector::new(config).with_base_url(mock_server.uri());

        // History carries a ToolCall signature (as if minted by a different
        // provider before a mid-chat switch to Gemini).
        let prompt_data = LlmPrompt {
            system: None,
            system_volatile_offset: None,
            turn_scoped: Vec::new(),
            history_rewritten: false,
            messages: vec![
                crate::llm::ChatMessage {
                    role: crate::llm::ChatRole::Assistant,
                    content: vec![crate::llm::ContentBlock::ToolCall {
                        id: "call_1".to_string(),
                        name: "search".to_string(),
                        arguments: serde_json::json!({"q": "x"}),
                        signature: Some("foreign-provider-sig".to_string()),
                    }],
                },
                crate::llm::ChatMessage {
                    role: crate::llm::ChatRole::Tool,
                    content: vec![crate::llm::ContentBlock::ToolResult {
                        call_id: "call_1".to_string(),
                        name: "search".to_string(),
                        content: serde_json::json!({"ok": true}),
                    }],
                },
                crate::llm::ChatMessage {
                    role: crate::llm::ChatRole::User,
                    content: vec![crate::llm::ContentBlock::Text {
                        text: "Continue.".to_string(),
                    }],
                },
            ],
            tools: vec![],
        };

        let (tx, mut rx) = mpsc::unbounded_channel();
        connector
            .generate_content_stream(prompt_data, tx, None, None)
            .await;

        let mut recovered = false;
        while let Some(msg) = rx.recv().await {
            match msg {
                StreamMessage::Error { message } => panic!("unexpected error: {}", message),
                StreamMessage::Text { content, .. } if content.contains("Recovered") => {
                    recovered = true;
                }
                _ => {}
            }
        }
        assert!(
            recovered,
            "expected the retried (stripped) request to succeed"
        );
    }

    #[test]
    fn mid_conversation_system_messages_merge_into_user_turns_as_context() {
        use crate::llm::{ChatMessage, ChatRole, ContentBlock, LlmPrompt};
        let text = |role, t: &str| ChatMessage {
            role,
            content: vec![ContentBlock::Text { text: t.into() }],
        };
        let prompt = LlmPrompt {
            system: Some("persona".into()),
            system_volatile_offset: None,
            turn_scoped: vec![2, 5],
            history_rewritten: false,
            messages: vec![
                text(ChatRole::User, "hi"),
                text(ChatRole::System, "L1"),
                text(ChatRole::System, "T1"),
                ChatMessage {
                    role: ChatRole::Assistant,
                    content: vec![ContentBlock::ToolCall {
                        id: "c1".into(),
                        name: "x".into(),
                        arguments: serde_json::json!({}),
                        signature: None,
                    }],
                },
                ChatMessage {
                    role: ChatRole::Tool,
                    content: vec![ContentBlock::ToolResult {
                        call_id: "c1".into(),
                        name: "x".into(),
                        content: serde_json::json!("ok"),
                    }],
                },
                text(ChatRole::System, "T2"),
            ],
            tools: vec![],
        };
        let config = GeminiConfig {
            api_key: Some("test-key".to_string()),
            chat_model: "gemini-2.5-pro".to_string(),
            summary_model: "gemini-2.5-flash".to_string(),
            thinking_enabled: false,
            thinking_level: "high".to_string(),
            thinking_budget: None,
            model_slots: vec![],
            context_tuning: Default::default(),
            context_caching_enabled: false,
            cache_ttl_seconds: 300,
        };
        let connector = GeminiConnector::new(config);
        let native = connector.to_native_request(&prompt, true);
        let contents = native["contents"].as_array().unwrap();
        // Strict user/model alternation: no consecutive same-role turns.
        let roles: Vec<&str> = contents.iter().map(|c| c["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "model", "user"]);
        let texts = |i: usize| -> Vec<String> {
            contents[i]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|p| p["text"].as_str().map(str::to_string))
                .collect()
        };
        assert_eq!(texts(0), ["hi", "[Context]\nL1", "[Context]\nT1"]);
        let first = &contents[2]["parts"][0];
        assert!(
            first.get("functionResponse").is_some() || first.get("function_response").is_some(),
            "{first}"
        );
        assert_eq!(texts(2), ["[Context]\nT2"]);
        assert_eq!(native, connector.to_native_request(&prompt, true));
    }
}
