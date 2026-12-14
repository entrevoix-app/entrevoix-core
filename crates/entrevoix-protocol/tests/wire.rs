//! Round-trips against payloads from entrevoix-backend's tests and handlers.
//! No Swift tests cover this crate: the Swift clients do not call the backend yet.

use entrevoix_protocol::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn round_trip<T: Serialize + DeserializeOwned>(payload: Value) -> T {
    let decoded: T = serde_json::from_value(payload.clone()).unwrap();
    assert_eq!(serde_json::to_value(&decoded).unwrap(), payload);
    decoded
}

#[test]
fn auth_requests_round_trip() {
    // entrevoix-backend/tests/transcription_server_acceptance.rs:498, 519, 526
    round_trip::<StartRequest>(json!({"profile":"web","code_challenge":"challenge"}));
    round_trip::<CompleteRequest>(json!({"completion_code":"c","code_verifier":"v"}));
    round_trip::<RefreshRequest>(json!({"refresh_token":"r"}));
}

#[test]
fn auth_responses_round_trip() {
    // entrevoix-backend/src/auth.rs StartResponse and Tokens
    round_trip::<StartResponse>(json!({"authorization_url":"https://example.test/authorize"}));
    round_trip::<Tokens>(json!({"access_token":"a","refresh_token":"r","expires_in":900}));
}

#[test]
fn account_snapshot_round_trips() {
    // entrevoix-backend/tests/transcription_server_acceptance.rs:41-44 and src/domain.rs AccountSnapshot
    let me: AccountSnapshot = round_trip(json!({
        "account_id":"9f1c2a7e-0000-4000-8000-000000000001","utc_day":20000,"resets_at":1728086400,
        "daily_audio_seconds":60,"daily_cleanups":2,"used_audio_seconds":0,"used_cleanups":0,
        "remaining_audio_seconds":60,"remaining_cleanups":2,"prepaid_audio_seconds":0,"prepaid_cleanups":0
    }));
    assert_eq!(me.resets_at % 86_400, 0);
}

#[test]
fn transcription_and_cleanup_round_trip() {
    // entrevoix-backend/tests/transcription_server_acceptance.rs:70-75
    round_trip::<Transcription>(json!({
        "text":"private dictated sentence 17","request_id":"9f1c2a7e-0000-4000-8000-000000000002",
        "duration_seconds":6,"charged_seconds":6
    }));
    round_trip::<CleanupRequest>(
        json!({"text":"private dictated sentence 17","prompt":"Preserve all facts; fix punctuation only. € é\nNo additions."}),
    );
    round_trip::<CleanedText>(
        json!({"text":"Private cleaned sentence 17.","request_id":"9f1c2a7e-0000-4000-8000-000000000003"}),
    );
}

#[test]
fn catalog_response_round_trips_with_null_product_ids() {
    // Catalog: entrevoix-backend/tests/billing_acceptance.rs:351 (with a null Apple id from
    // tests/hexagonal_network_adapters_acceptance.rs:154); envelope: src/controllers/billing.rs `catalog`.
    let response: CatalogResponse = round_trip(json!({
        "catalog":{"version":"fixture-v1","free":{"audio_seconds":0,"cleanups":0},
            "plans":[{"id":"pro","audio_seconds":3600,"cleanups":100,"stripe_price_id":"price_pro","apple_product_id":null}],
            "credits":{"stripe_audio_price_id":"price_audio","stripe_cleanup_price_id":"price_cleanup","stripe_currency":"eur",
                "stripe_audio_unit_minor":4,"stripe_cleanup_unit_minor":2,"max_minutes":1000,"max_cleanups":1000,
                "apple_audio_product_id":null,"apple_cleanup_product_id":"apple_cleanup"}},
        "apple_credit_units":{"audio_seconds":600,"cleanups":10},
        "credits_expire":false,"cash_redemption":false,
        "refund_policy":"non_refundable_except_required_or_approved_exception"
    }));
    assert_eq!(response.catalog.plans[0].apple_product_id, None);
}

#[test]
fn checkout_request_defaults_missing_quantities() {
    // entrevoix-backend/tests/transcription_server_acceptance.rs:605
    let credits: CheckoutRequest = serde_json::from_value(json!({"minutes":1})).unwrap();
    assert_eq!(
        credits,
        CheckoutRequest {
            minutes: 1,
            cleanups: 0,
            plan_id: None
        }
    );
    // entrevoix-backend/src/billing.rs CheckoutRequest: plan_id alone is a subscription checkout.
    let plan = round_trip::<CheckoutRequest>(json!({"minutes":0,"cleanups":0,"plan_id":"pro"}));
    assert_eq!(plan.plan_id.as_deref(), Some("pro"));
}

#[test]
fn billing_bodies_round_trip() {
    // entrevoix-backend/tests/billing_acceptance.rs:455, 888 and src/billing.rs CheckoutResponse
    round_trip::<CheckoutResponse>(json!({
        "order_id":"9f1c2a7e-0000-4000-8000-000000000004","url":"https://checkout.stripe.com/c/pay/fixture"
    }));
    round_trip::<PortalResponse>(json!({"url":"https://billing.stripe.com/p/session/fixture"}));
    // entrevoix-backend/tests/transcription_server_acceptance.rs:609
    round_trip::<AppleTransaction>(json!({"signed_transaction":"bad"}));
}

#[test]
fn error_bodies_round_trip() {
    // entrevoix-backend/tests/transcription_server_acceptance.rs:168, 207, 318, 390, 546, 626, 666
    for (code, expected) in [
        ("upload_too_large", ErrorCode::UploadTooLarge),
        ("unauthorized", ErrorCode::Unauthorized),
        ("not_ready", ErrorCode::NotReady),
        ("media_capacity_reached", ErrorCode::MediaCapacityReached),
        ("auth_capacity_reached", ErrorCode::AuthCapacityReached),
        (
            "billing_capacity_reached",
            ErrorCode::BillingCapacityReached,
        ),
        ("invalid_json", ErrorCode::InvalidJson),
        ("quota_exceeded", ErrorCode::QuotaExceeded),
        (
            "unsupported_audio_format",
            ErrorCode::UnsupportedAudioFormat,
        ),
    ] {
        let body: ErrorBody = round_trip(json!({ "error": code }));
        assert_eq!(body.error, expected);
    }
}

#[test]
fn unknown_error_code_still_decodes() {
    let body: ErrorBody = serde_json::from_value(json!({"error":"stripe_event"})).unwrap();
    assert_eq!(body.error, ErrorCode::Unknown);
}

#[test]
fn sniff_matches_backend_magic_bytes() {
    // entrevoix-backend/src/media.rs MediaService::decode
    let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    assert_eq!(AudioUploadFormat::sniff(&wav), Some(AudioUploadFormat::Wav));
    wav.truncate(11);
    assert_eq!(AudioUploadFormat::sniff(&wav), None);
    assert_eq!(
        AudioUploadFormat::sniff(b"\0\0\0\x20ftypM4A "),
        Some(AudioUploadFormat::M4a)
    );
    assert_eq!(AudioUploadFormat::sniff(b"fLaC\0\0\0\x22\0\0\0\0"), None);
}

#[test]
fn debug_redacts_secrets_and_user_text() {
    let secret = "s3cr3t-value";
    let printed = [
        format!(
            "{:?}",
            CompleteRequest {
                completion_code: secret.into(),
                code_verifier: secret.into(),
            }
        ),
        format!(
            "{:?}",
            RefreshRequest {
                refresh_token: secret.into(),
            }
        ),
        format!(
            "{:?}",
            Tokens {
                access_token: secret.into(),
                refresh_token: secret.into(),
                expires_in: 3600,
            }
        ),
        format!(
            "{:?}",
            Transcription {
                text: secret.into(),
                request_id: "req-1".into(),
                duration_seconds: 1,
                charged_seconds: 1,
            }
        ),
        format!(
            "{:?}",
            CleanupRequest {
                text: secret.into(),
                prompt: secret.into(),
            }
        ),
        format!(
            "{:?}",
            CleanedText {
                text: secret.into(),
                request_id: "req-1".into(),
            }
        ),
    ];
    for output in printed {
        assert!(!output.contains(secret), "{output}");
        assert!(output.contains("<redacted>"), "{output}");
    }
}
