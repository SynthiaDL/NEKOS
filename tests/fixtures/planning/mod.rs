// Frozen empty stored payloads for the named historical schema versions.
// Add scenario-specific historical fields in the test; never derive these from current state.
pub fn state(version: u32) -> serde_json::Value {
    let source = match version {
        16 => include_str!("v16.json"),
        17 => include_str!("v17.json"),
        18 => include_str!("v18.json"),
        19 => include_str!("v19.json"),
        20 => include_str!("v20.json"),
        22 => include_str!("v22.json"),
        24 => include_str!("v24.json"),
        25 => include_str!("v25.json"),
        _ => panic!("no frozen planning fixture for v{version}"),
    };
    serde_json::from_str(source).unwrap()
}
