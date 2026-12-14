//! Wire protocol shared by Entrevoix clients and `entrevoix-backend`.
//!
//! Upload formats and limits, the stable error code vocabulary, and the JSON
//! bodies of the client-facing endpoints. JSON matches the backend's serde
//! output field for field. No I/O; identifiers (UUIDs) stay as strings.
//!
//! Out of scope: `/health`, `/ready`, the browser-only `/auth/{provider}/callback`
//! redirect and the Stripe/StoreKit webhooks.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Largest accepted audio file in `POST /v1/transcriptions` (32 MiB).
pub const MAX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;
/// Extra multipart envelope allowed on top of [`MAX_UPLOAD_BYTES`].
pub const MULTIPART_ENVELOPE_BYTES: usize = 64 * 1024;
/// Longest decodable audio, in seconds.
pub const MAX_AUDIO_SECONDS: i64 = 600;
/// UTF-8 byte limit of `CleanupRequest::text`.
pub const MAX_CLEANUP_TEXT_BYTES: usize = 100_000;
/// UTF-8 byte limit of `CleanupRequest::prompt`.
pub const MAX_CLEANUP_PROMPT_BYTES: usize = 16_000;
/// The only multipart field accepted by `POST /v1/transcriptions`.
pub const UPLOAD_FIELD_NAME: &str = "file";
/// Required on `POST /v1/transcriptions` and `POST /v1/cleanup`; 1 to 128 bytes.
pub const IDEMPOTENCY_KEY_HEADER: &str = "Idempotency-Key";
pub const MAX_IDEMPOTENCY_KEY_BYTES: usize = 128;
/// Longest bearer access token the backend reads.
pub const MAX_BEARER_TOKEN_BYTES: usize = 8192;

/// Audio container accepted by the backend. FLAC is not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioUploadFormat {
    /// RIFF/WAVE, PCM.
    Wav,
    /// MPEG-4 audio (AAC).
    M4a,
}

impl AudioUploadFormat {
    /// Detects the format the way the backend does: by magic bytes, not by filename.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 12 {
            None
        } else if &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
            Some(Self::Wav)
        } else if &bytes[4..8] == b"ftyp" {
            Some(Self::M4a)
        } else {
            None
        }
    }

    pub fn filename(self) -> &'static str {
        match self {
            Self::Wav => "audio.wav",
            Self::M4a => "audio.m4a",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Wav => "audio/wav",
            Self::M4a => "audio/mp4",
        }
    }
}

/// Body of every backend error response.
///
/// A 413 emitted by the reverse proxy may arrive as plain text instead of JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorCode,
}

/// Error codes the client-facing endpoints can return. Webhook-only and
/// startup/configuration codes are left out and decode as [`ErrorCode::Unknown`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    // Generic (controllers/mod.rs).
    Unauthorized,
    Forbidden,
    NotFound,
    UploadTooLarge,
    QuotaExceeded,
    DatabaseUnavailable,
    InternalError,
    InvalidJson,
    IdempotencyKeyRequired,
    AuthCapacityReached,
    BillingCapacityReached,
    MediaCapacityReached,
    NotReady,
    // Quota and idempotency.
    OperationAlreadyProcessed,
    ReservationCancelled,
    ReservationExpired,
    QuantityOverflow,
    // Transcription upload and decoding.
    InvalidMultipart,
    OneAudioFileRequired,
    AudioFileRequired,
    AudioUploadSize,
    UnsupportedAudioFormat,
    MediaBusy,
    AudioDecoderUnavailable,
    AudioDecoderTimeout,
    AudioDecodeFailed,
    AudioDurationLimit,
    InvalidAudioChunks,
    InvalidAudioDuration,
    InvalidAudio,
    TranscriptionUpstreamFailed,
    InvalidTranscriptionResponse,
    EmptyTranscription,
    // Cleanup.
    CleanupInputSize,
    InvalidCleanupInput,
    CleanupUpstreamFailed,
    CleanupIncompleteResponse,
    InvalidCleanupResponse,
    EmptyCleanup,
    // Upstream media service.
    UnexpectedMediaStatus,
    MediaResponseReadFailed,
    MediaResponseTooLarge,
    InvalidMediaResponse,
    // Sign-in.
    UnsupportedProvider,
    UnknownAuthProfile,
    InvalidPkceChallenge,
    OidcDiscoveryFailed,
    // Checkout, portal and Apple verification.
    CreditQuantity,
    MixedCheckout,
    EmptyCheckout,
    Plan,
    StripePlanUnavailable,
    StripeCreditUnavailable,
    StripeAudioUnavailable,
    StripeCleanupUnavailable,
    StripeUnavailable,
    StripeCheckoutUrl,
    StripePortalUrl,
    StripeCustomerMismatch,
    StripeCatalogPriceMismatch,
    AppleUnavailable,
    AppleOcspUnavailable,
    ApplePayloadSize,
    AppleProductType,
    AppleQuantity,
    PurchaseMismatch,
    PurchaseOwnerMismatch,
    SubscriptionOwnerMismatch,
    /// Any code this client does not know yet.
    #[serde(other)]
    Unknown,
}

/// `POST /v1/oauth/{provider}/start`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRequest {
    pub profile: String,
    pub code_challenge: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartResponse {
    pub authorization_url: String,
}

/// `POST /v1/oauth/complete`
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteRequest {
    pub completion_code: String,
    pub code_verifier: String,
}

/// `POST /v1/oauth/refresh`
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

/// Response of `/v1/oauth/complete` and `/v1/oauth/refresh`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
}

/// `GET /v1/me`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSnapshot {
    pub account_id: String,
    pub utc_day: i64,
    pub resets_at: i64,
    pub daily_audio_seconds: i64,
    pub daily_cleanups: i64,
    pub used_audio_seconds: i64,
    pub used_cleanups: i64,
    pub remaining_audio_seconds: i64,
    pub remaining_cleanups: i64,
    pub prepaid_audio_seconds: i64,
    pub prepaid_cleanups: i64,
}

/// `POST /v1/transcriptions` (multipart field [`UPLOAD_FIELD_NAME`]).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcription {
    pub text: String,
    pub request_id: String,
    pub duration_seconds: i64,
    pub charged_seconds: i64,
}

/// `POST /v1/cleanup`
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupRequest {
    pub text: String,
    pub prompt: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanedText {
    pub text: String,
    pub request_id: String,
}

/// `GET /v1/billing/catalog`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogResponse {
    pub catalog: Catalog,
    pub apple_credit_units: Allowance,
    pub credits_expire: bool,
    pub cash_redemption: bool,
    pub refund_policy: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: String,
    pub free: Allowance,
    pub plans: Vec<Plan>,
    pub credits: CreditCatalog,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allowance {
    pub audio_seconds: i64,
    pub cleanups: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub id: String,
    pub audio_seconds: i64,
    pub cleanups: i64,
    pub stripe_price_id: Option<String>,
    pub apple_product_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditCatalog {
    pub stripe_audio_price_id: Option<String>,
    pub stripe_cleanup_price_id: Option<String>,
    pub stripe_currency: String,
    pub stripe_audio_unit_minor: i64,
    pub stripe_cleanup_unit_minor: i64,
    pub max_minutes: i64,
    pub max_cleanups: i64,
    pub apple_audio_product_id: Option<String>,
    pub apple_cleanup_product_id: Option<String>,
}

/// `POST /v1/billing/checkout`: either `plan_id` alone, or credit `minutes`/`cleanups`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutRequest {
    #[serde(default)]
    pub minutes: i64,
    #[serde(default)]
    pub cleanups: i64,
    pub plan_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutResponse {
    pub order_id: String,
    pub url: String,
}

/// `POST /v1/billing/portal`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalResponse {
    pub url: String,
}

/// `POST /v1/billing/apple/verify`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppleTransaction {
    pub signed_transaction: String,
}

// Secrets and user text never reach logs: `Debug` redacts them.
const REDACTED: &str = "<redacted>";

impl fmt::Debug for CompleteRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompleteRequest")
            .field("completion_code", &REDACTED)
            .field("code_verifier", &REDACTED)
            .finish()
    }
}

impl fmt::Debug for RefreshRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshRequest")
            .field("refresh_token", &REDACTED)
            .finish()
    }
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tokens")
            .field("access_token", &REDACTED)
            .field("refresh_token", &REDACTED)
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

impl fmt::Debug for Transcription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transcription")
            .field("text", &REDACTED)
            .field("request_id", &self.request_id)
            .field("duration_seconds", &self.duration_seconds)
            .field("charged_seconds", &self.charged_seconds)
            .finish()
    }
}

impl fmt::Debug for CleanupRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CleanupRequest")
            .field("text", &REDACTED)
            .field("prompt", &REDACTED)
            .finish()
    }
}

impl fmt::Debug for CleanedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CleanedText")
            .field("text", &REDACTED)
            .field("request_id", &self.request_id)
            .finish()
    }
}
