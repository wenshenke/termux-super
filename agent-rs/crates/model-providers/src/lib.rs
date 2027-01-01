//! # model-providers
//!
//! Provider-agnostic model access layer for the Termux Agent. This crate implements
//! the frozen kernel contracts from `agent-core` ([`ModelClient`],
//! [`ModelResolver`]) and speaks the three wire protocols defined in design §5.2:
//!
//! * **OpenAI Chat Completions** (`/chat/completions`)
//! * **OpenAI Responses API** (`/responses`)
//! * **Anthropic Messages API** (`/v1/messages`)
//!
//! ## Architecture
//!
//! | Module | Responsibility |
//! |---|---|
//! | [`config`] | Runtime configuration DTOs (`ProviderDefinition`, `ModelDefinition`, `ProviderOptions`) and the [`ProviderRegistry`] resolver. |
//! | [`sse`] | Zero-dependency incremental SSE byte-stream parser (half-line reassembly, incremental UTF-8 decoding, `[DONE]`). |
//! | [`accumulator`] | Per-slot tool-call argument accumulation; malformed JSON never panics. |
//! | [`adapters`] | The three protocol adapters: request-body construction and SSE payload → unified [`AssistantDelta`] mapping. |
//! | [`client`] | reqwest transport: retry/backoff policy, idle timeouts, cancellation, terminal message assembly. |
//! | [`state`] | Per-request stream accumulation state shared by all adapters. |
//! | [`error`] | Status → [`ModelError`] classification, retry policy, `Retry-After` and backoff computation. |
//!
//! ## How the assembly layer uses this crate
//!
//! The runtime (`agent-runtime`) reads `models.json` and `auth.json` from the
//! session store, converts them into [`ProviderDefinition`]s and a
//! `BTreeMap<provider, api_key>`, then constructs a [`ProviderRegistry`]. The
//! kernel receives the registry as an `Arc<dyn ModelResolver>` and, for each
//! turn, calls [`ModelClient::stream`] with a resolved [`ResolvedModel`] and a
//! [`ModelRequest`].
//!
//! ## Security
//!
//! API keys live only in memory inside the registry. They are attached as HTTP
//! headers per request and are never written to logs, session files, or the
//! environment of spawned tool processes. Tests use only constructed mock byte
//! streams and a loopback TCP listener — no real network calls.

pub mod accumulator;
pub mod adapters;
pub mod client;
pub mod config;
pub mod error;
pub mod sse;
pub mod state;

#[cfg(test)]
mod e2e;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod testutil;

pub use accumulator::ToolCallAccumulator;
pub use adapters::default_base_url;
pub use config::{
    validate, ModelDefinition, ProviderDefinition, ProviderOptions, ProviderRegistry,
};

pub use agent_core::model::{
    ModelClient, ModelError, ModelErrorKind, ModelInfo, ModelRequest, ModelResolver, ModelStream,
    ProviderApi, ResolvedModel,
};
pub use agent_protocol::AssistantDelta;
