use super::*;

#[test]
fn branch_times_only_resolves_ancestors_of_the_document() {
    let turns = [
        ("root", None, 1),
        ("left", Some("root"), 2),
        ("left-tip", Some("left"), 5),
        ("right", Some("root"), 2),
        ("right-tip", Some("right"), 4),
        ("other-root", None, 1),
    ]
    .into_iter()
    .map(|(id, parent, number)| {
        (
            id.to_owned(),
            TurnMetadata {
                session_id: "s".to_owned(),
                parent: parent.map(str::to_owned),
                number,
                time: id.to_owned(),
            },
        )
    })
    .collect();
    let times = BranchTimes::new(&turns);
    for head in turns.keys() {
        for number in 0..=6 {
            let expected = std::iter::successors(turns.get(head), |turn| {
                turn.parent.as_ref().and_then(|id| turns.get(id))
            })
            .find(|turn| turn.number == number)
            .map(|turn| turn.time.as_str());
            assert_eq!(
                times.at(head, number),
                expected,
                "head={head}, number={number}"
            );
        }
    }
}
