use super::is_provider_context_limit_message;

#[test]
fn provider_context_limit_classifier_distinguishes_input_overflow_from_output_limits() {
    assert!(is_provider_context_limit_message(
        Some("context_length_exceeded"),
        "request failed"
    ));
    assert!(is_provider_context_limit_message(
        Some("contextWindowExceeded"),
        "failed"
    ));
    assert!(is_provider_context_limit_message(
        None,
        "This model's maximum context length is 128000 tokens."
    ));
    assert!(is_provider_context_limit_message(
        None,
        "The input token count (600000) exceeds the maximum number of tokens allowed (512000)."
    ));
    assert!(is_provider_context_limit_message(
        None,
        "Prompt is too long: 210000 tokens > 200000 maximum"
    ));
    assert!(is_provider_context_limit_message(
        None,
        "input tokens + max_output_tokens exceeds context window"
    ));
    assert!(!is_provider_context_limit_message(
        None,
        "completion_tokens exceeds the maximum number of tokens allowed for output"
    ));
    assert!(!is_provider_context_limit_message(
        None,
        "max_output_tokens must be <= 8192"
    ));
    assert!(!is_provider_context_limit_message(
        Some("rate_limit_exceeded"),
        "rate limit reached"
    ));
}
