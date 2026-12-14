//! Checks the suspending fakes resume like Swift's continuations.

use std::path::Path;
use std::sync::Arc;

use entrevoix_core::ports::{MicrophonePermissionRequesting, SpeechTranscribing};
use entrevoix_core::test_support::{
    ControlledTranscriber, PendingPermissionProvider, stub_error, test_stt_configuration,
};

#[tokio::test]
async fn controlled_fakes_resume_when_resolved() {
    let transcriber = Arc::new(ControlledTranscriber::default());
    let call = tokio::spawn({
        let transcriber = transcriber.clone();
        async move {
            transcriber
                .transcribe(
                    Path::new("a.wav"),
                    &test_stt_configuration(),
                    "key",
                    None,
                    None,
                )
                .await
        }
    });
    while transcriber.call_count() == 0 {
        tokio::task::yield_now().await;
    }
    transcriber.fail(stub_error());
    assert_eq!(call.await.unwrap(), Err(stub_error()));

    let permission = Arc::new(PendingPermissionProvider::default());
    let request = tokio::spawn({
        let permission = permission.clone();
        async move { permission.request_microphone_permission().await }
    });
    while !permission.is_pending() {
        tokio::task::yield_now().await;
    }
    permission.resolve_permission(true);
    assert!(request.await.unwrap());
    assert!(!permission.is_pending());
}
