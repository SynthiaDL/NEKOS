use super::{Error, image_rpc_error, turn_input};
use serde_json::json;

#[test]
fn a_reference_adds_exactly_one_inline_png_to_the_text_input() {
    let png = b"\x89PNG\r\n\x1a\n\xff\x00";
    let limit = png.len() as u64;
    let text = json!({"type":"text", "text":"fixture", "text_elements":[]});
    assert_eq!(turn_input("fixture", None, limit).unwrap(), json!([text]));
    assert_eq!(
        turn_input("fixture", Some(png), limit).unwrap(),
        json!([text,{"type":"image","url":"data:image/png;base64,iVBORw0KGgr/AA=="}])
    );
    assert!(turn_input("fixture", Some(png), limit - 1).is_err());
    assert!(turn_input("fixture", Some(b"not PNG"), limit).is_err());
    assert!(turn_input("fixture", Some(&[]), limit).is_err());
}

#[test]
fn rejected_image_inputs_cannot_be_echoed_in_diagnostics() {
    let echo = "bad input data:image/png;base64,secret";
    let error = image_rpc_error(Error::AppServer(echo.into()));
    assert!(!error.to_string().contains("secret"));
    let limit = crate::ContextLimitError::provider_reported("codex-app-server", "test", None, echo);
    let error = image_rpc_error(Error::ContextLimit(Box::new(limit)));
    assert!(matches!(error, Error::ContextLimit(_)));
    assert!(!error.to_string().contains("secret"));
}
