use super::*;
use tempfile::tempdir;

#[test]
fn citation_batch_checks_later_documents_and_rejects_missing_inputs() {
    let dir = tempdir().unwrap();
    let first = dir.path().join("first.md");
    let second = dir.path().join("second.md");
    fs::write(&first, "来源见 `vanilla:known`。").unwrap();
    fs::write(&second, "来源见 `vanilla:unknown`。").unwrap();
    let known = BTreeSet::from(["vanilla:known".to_owned()]);
    let mut report = CheckReport::default();
    check_markdown_citations(&[&first, &second], &known, &mut report).unwrap();
    assert_eq!(report.markdown_file_count, 2);
    assert_eq!(report.markdown_citation_count, 2);
    assert_eq!(report.errors.len(), 1);
    assert!(report.errors[0].contains("second.md"));
    assert!(report.errors[0].contains("vanilla:unknown"));

    fs::remove_file(&second).unwrap();
    let error =
        check_markdown_citations(&[&first, &second], &known, &mut CheckReport::default())
            .unwrap_err();
    assert!(error.contains("second.md"));
}

#[test]
fn test_parse_lines_spec_valid_and_invalid() {
    assert_eq!(parse_lines_spec("150").unwrap(), vec![150]);
    assert_eq!(
        parse_lines_spec("150-153").unwrap(),
        vec![150, 151, 152, 153]
    );
    assert_eq!(parse_lines_spec("150..152").unwrap(), vec![150, 151, 152]);
    assert_eq!(
        parse_lines_spec("150, 152, 155").unwrap(),
        vec![150, 152, 155]
    );
    assert_eq!(
        parse_lines_spec("10-12, 15..16, 20").unwrap(),
        vec![10, 11, 12, 15, 16, 20]
    );

    assert!(parse_lines_spec("").is_err());
    assert!(parse_lines_spec("15-10").is_err());
    assert!(parse_lines_spec("abc").is_err());
}

#[test]
fn test_detect_tsv_columns() {
    let with_voice = "Name\tVoice\tDialogue\tH\tEmotion\tAction\n";
    assert_eq!(detect_tsv_columns(with_voice).unwrap(), (0, 2));

    let without_voice = "Name\tDialogue\tH\tEmotion\tAction\n";
    assert_eq!(detect_tsv_columns(without_voice).unwrap(), (0, 1));

    let missing = "Name\tVoice\tH\n";
    assert!(detect_tsv_columns(missing).is_err());
}

#[test]
fn test_extract_tsv_excerpt_and_upsert_source() {
    let dir = tempdir().unwrap();
    let tsv_path = dir.path().join("sample.tsv");
    let tsv_content = "Name\tVoice\tDialogue\tH\tEmotion\tAction\n\
                           巧克力\tsyo_001\t今天天气真好喵！\t0.0\t开心\t微笑\n\
                           香草\tvani_001\t确实是适合小憩的天气。\t0.0\t平静\t点头\n";
    fs::write(&tsv_path, tsv_content).unwrap();

    let (excerpt, hash) = extract_tsv_excerpt(&tsv_path, &[2, 3]).unwrap();
    assert_eq!(excerpt.len(), 2);
    assert_eq!(excerpt[0].line, 2);
    assert_eq!(excerpt[0].speaker, "巧克力");
    assert_eq!(excerpt[0].text, "今天天气真好喵！");
    assert_eq!(excerpt[1].line, 3);
    assert_eq!(excerpt[1].speaker, "香草");
    assert_eq!(excerpt[1].text, "确实是适合小憩的天气。");
    assert_eq!(hash, file_sha256(&tsv_path).unwrap());

    let evidence_path = dir.path().join("evidence.json");
    let empty_catalog = CharacterizationEvidenceFile {
        schema_version: 1,
        purpose: "test".into(),
        limits: vec![],
        candidates: vec![],
        facet_interpretations: vec![],
        sources: BTreeMap::new(),
        guide_interpretations: vec![],
    };
    empty_catalog.save_to_path(&evidence_path).unwrap();

    let upserted = upsert_source(
        &evidence_path,
        "test:sample_source",
        &tsv_path,
        "2-3",
        "测试摘录",
    )
    .unwrap();

    assert_eq!(upserted.id, "test:sample_source");
    assert_eq!(upserted.start_line, 2);
    assert_eq!(upserted.end_line, 3);
    assert_eq!(upserted.topic.as_deref(), Some("测试摘录"));

    let reloaded = CharacterizationEvidenceFile::load_from_path(&evidence_path).unwrap();
    assert!(reloaded.sources.contains_key("test:sample_source"));
}

#[test]
fn test_extract_markdown_citations() {
    let md = "来源证据见 `vanilla:V1P039`，复用 `azuki:V3_dress_affection`。\n\
                  双子亲吻复核来源见 `vanilla_chocola:V4_romantic_affection`。\n\
                  打扫自夸片段（`four_facets:H05`）。\n\
                  独立音乐 facet 来源见 `cinnamon:V3S005` 与 `cinnamon_5`。\n\
                  草莓侧面来源见 `fraise_closeness`。\n\
                  此处 `raw_transcripts/v15538_zh_no_h.tsv:100` 应被跳过。\n";

    let citations = extract_markdown_evidence_citations(md);
    assert!(citations.contains("vanilla:V1P039"));
    assert!(citations.contains("azuki:V3_dress_affection"));
    assert!(citations.contains("vanilla_chocola:V4_romantic_affection"));
    assert!(citations.contains("four_facets:H05"));
    assert!(citations.contains("cinnamon:V3S005"));
    assert!(citations.contains("cinnamon_5"));
    assert!(citations.contains("fraise_closeness"));
    assert!(!citations.iter().any(|c| c.contains("raw_transcripts")));
}

#[test]
fn test_check_evidence_detects_duplicate_and_dangling() {
    let dir = tempdir().unwrap();
    let evidence_path = dir.path().join("invalid_evidence.json");

    let bad_catalog = CharacterizationEvidenceFile {
        schema_version: 1,
        purpose: "test".into(),
        limits: vec![],
        candidates: vec![
            CandidateEvidence {
                id: "test:dup".into(),
                source_refs: vec!["missing:source".into()],
                source_assessment_scope: None,
                portability: None,
            },
            CandidateEvidence {
                id: "test:dup".into(),
                source_refs: vec![],
                source_assessment_scope: None,
                portability: None,
            },
        ],
        facet_interpretations: vec![],
        sources: BTreeMap::new(),
        guide_interpretations: vec![],
    };
    bad_catalog.save_to_path(&evidence_path).unwrap();

    let report = check_evidence(&evidence_path, &[], None).unwrap();
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("duplicate candidate id 'test:dup'"))
    );
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("references unknown source 'missing:source'"))
    );
}

#[test]
fn test_upsert_remove_candidate_and_facet_interpretation() {
    let dir = tempdir().unwrap();
    let evidence_path = dir.path().join("evidence.json");
    let make_src = |id: &str| SourceExcerpt {
        id: id.into(),
        file: "raw_transcripts/sample.tsv".into(),
        start_line: 2,
        end_line: 2,
        topic: None,
        excerpt: vec![],
        transcript_sha256: "abc".into(),
    };
    let mut sources = BTreeMap::new();
    sources.insert("s:shared".into(), make_src("s:shared"));
    sources.insert("s:exclusive".into(), make_src("s:exclusive"));
    sources.insert(
        "s:historical_unreferenced".into(),
        make_src("s:historical_unreferenced"),
    );

    let catalog = CharacterizationEvidenceFile {
        schema_version: 1,
        purpose: "test".into(),
        limits: vec![],
        candidates: vec![],
        facet_interpretations: vec![],
        sources,
        guide_interpretations: vec![],
    };
    catalog.save_to_path(&evidence_path).unwrap();

    assert!(
        upsert_candidate(
            &evidence_path,
            "chocola_kashou:test_one",
            Some(vec!["s:unknown".into()]),
            None,
            None,
        )
        .is_err()
    );

    let inserted = upsert_candidate(
        &evidence_path,
        "chocola_kashou:test_one",
        Some(vec!["s:shared".into(), "s:exclusive".into()]),
        Some("initial portability".into()),
        Some("initial scope".into()),
    )
    .unwrap();
    assert_eq!(inserted.source_refs.len(), 2);

    let updated = upsert_candidate(
        &evidence_path,
        "chocola_kashou:test_one",
        None,
        Some("updated portability".into()),
        None,
    )
    .unwrap();
    assert_eq!(updated.portability.as_deref(), Some("updated portability"));
    assert_eq!(
        updated.source_assessment_scope.as_deref(),
        Some("initial scope")
    );
    assert_eq!(updated.source_refs, vec!["s:shared", "s:exclusive"]);

    let facet = upsert_facet_interpretation(
        &evidence_path,
        "chocola_3",
        None,
        Some(vec!["s:shared".into()]),
        Some("facet reason".into()),
        Some(vec!["limit 1".into()]),
    )
    .unwrap();
    assert_eq!(facet.entry_id(), "chocola_3");

    let removed =
        remove_candidates(&evidence_path, &["chocola_kashou:test_one".into()], true).unwrap();
    assert_eq!(removed.removed_candidates, vec!["chocola_kashou:test_one"]);
    // Only s:exclusive becomes orphaned from this removal; s:shared is still used by chocola_3,
    // and s:historical_unreferenced was not owned by the removed candidate.
    assert_eq!(removed.pruned_sources, vec!["s:exclusive"]);

    let reloaded = CharacterizationEvidenceFile::load_from_path(&evidence_path).unwrap();
    assert!(reloaded.candidates.is_empty());
    assert!(reloaded.sources.contains_key("s:shared"));
    assert!(reloaded.sources.contains_key("s:historical_unreferenced"));
    assert!(!reloaded.sources.contains_key("s:exclusive"));
}
