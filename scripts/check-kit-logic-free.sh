#!/bin/sh
# K12 gate: fails when a Swift rule copy deleted from the Apple facade comes back. These rules
# live in the Rust core; Swift reaches them through EntrevoixFFI.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
symbols='CleanupTransformationPolicy|DictationRequest|TranscriptionRequest|TranscriptionTarget|CleanupRequest|CleanupTarget|CleanupPlan|CleanupPlanKind|CleanupStep|SpeechTranscribing|TextCleaning|SessionArbitrating|SessionKind|SessionLease|CodexCredentials|CodexAuthenticating|CodexCredentialsStoring|CodexAccessTokenProviding|AppleFoundationCleanupService|endpointURL|riskLevel|legacyCode|codexResponses|normalizeFixedOpenAIFields'

if grep -rnwE "$symbols" "$root/apple/Sources/EntrevoixKit" "$root/apple/Sources/EntrevoixAppleKit"; then
	echo "Deleted Swift rule symbols are back in the facade (see above)." >&2
	exit 1
fi
echo "EntrevoixKit and EntrevoixAppleKit hold no deleted rule symbol."
