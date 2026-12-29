use super::*;
use serde_json::json;

#[test]
fn selected_records_require_narrative_and_recompute_transitions_on_read() {
    let assets = crate::catalog_fixture::catalog();
    let original = json!({
        "status":"selected", "start":"living-dawn", "input_pages":1, "pages":2,
        "changes":[{"page":2,"background":"living-morning","narrative":"skip"}]
    });
    let check = |data| {
        Track {
            data,
            extension: None,
            direction: None,
            state: Unchecked,
        }
        .check(&assets, "living-dawn", &Registry::default(), 1, 2)
    };
    let accepted = check(serde_json::from_value(original.clone()).unwrap()).unwrap();
    assert_eq!(json!(accepted), original);
    assert_eq!(
        accepted.transitions().unwrap(),
        [None, Some(Transition::Skip)]
    );
    for change in [
        json!({"page":2,"background":"living-morning"}),
        json!({"page":2,"background":"living-morning","narrative":null}),
        json!({"page":2,"background":"living-morning","narrative":{"skip":null}}),
        json!({"page":2,"background":"living-morning","narrative":"fade"}),
        json!({"page":2,"background":"living-morning","narrative":"skip","transition":"cut"}),
    ] {
        let mut stored = original.clone();
        stored["changes"][0] = change;
        assert!(serde_json::from_value::<Data>(stored).is_err());
    }
    let mut conflict = original;
    conflict["changes"][0]["narrative"] = json!("door");
    assert_eq!(
        check(serde_json::from_value(conflict).unwrap()).unwrap_err(),
        "door 和 travel 要求不同地点"
    );
    let unavailable = check(Data::Unavailable {}).unwrap();
    assert!(unavailable.backgrounds().is_none());
    assert!(unavailable.transitions().is_none());

    // Fixed-catalog tracks must not accept a private ancestor start even when
    // the branch registry already contains that custom location.
    let mut registry = Registry::default();
    let open = Track {
        data: serde_json::from_value(json!({
            "status":"selected", "start":"living-dawn", "input_pages":0, "pages":1,
            "changes":[{"page":1,"background":"local-lane","narrative":"continuous"}]
        }))
        .unwrap(),
        extension: Some(
            serde_json::from_value(json!({
                "predictions": [],
                "additions": [{
                    "asset": uuid::Uuid::now_v7(),
                    "visual": {
                        "id": "local-lane", "title": "小路", "mode": "new_place",
                        "reference": null, "space": "门外石板路", "condition": "晴天"
                    }
                }]
            }))
            .unwrap(),
        ),
        direction: None,
        state: Unchecked,
    }
    .check(&assets, "living-dawn", &registry, 0, 1)
    .unwrap();
    registry.add(open.extension.as_ref().unwrap());
    let fixed_private_start = Track {
        data: serde_json::from_value(json!({
            "status":"selected", "start":"local-lane", "input_pages":0, "pages":1,
            "changes":[{"page":1,"background":"living-dawn","narrative":"continuous"}]
        }))
        .unwrap(),
        extension: None,
        direction: None,
        state: Unchecked,
    }
    .check(&assets, "local-lane", &registry, 0, 1);
    assert_eq!(fixed_private_start.unwrap_err(), "未知起图");
}
