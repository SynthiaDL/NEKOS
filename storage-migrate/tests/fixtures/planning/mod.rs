// Frozen empty stored payloads for supported historical versions and the current version.
// Add scenario-specific historical fields in the test; never derive these from current state.
pub fn state(version: u32) -> serde_json::Value {
    let source = match version {
        16 => include_str!("v16.json"),
        17 => include_str!("v17.json"),
        18 => include_str!("v18.json"),
        19 => include_str!("v19.json"),
        20 => include_str!("v20.json"),
        21 => include_str!("v21.json"),
        22 => include_str!("v22.json"),
        23 => include_str!("v23.json"),
        24 => include_str!("v24.json"),
        25 => include_str!("v25.json"),
        26 => include_str!("v26.json"),
        27 => include_str!("v27.json"),
        28 => include_str!("v28.json"),
        29 => include_str!("v29.json"),
        30 => include_str!("v30.json"),
        31 => include_str!("v31.json"),
        32 => include_str!("v32.json"),
        33 => include_str!("v33.json"),
        34 => include_str!("v34.json"),
        35 => include_str!("v35.json"),
        36 => include_str!("v36.json"),
        37 => include_str!("v37.json"),
        38 => include_str!("v38.json"),
        39 => include_str!("v39.json"),
        40 => include_str!("v40.json"),
        41 => include_str!("v41.json"),
        42 => include_str!("v42.json"),
        _ => panic!("no frozen planning fixture for v{version}"),
    };
    serde_json::from_str(source).unwrap()
}
