use std::collections::BTreeMap;
use std::fmt::Write as _;

use danmaku::{
    Config, Converter, DensityMode, Error, InputFile, InputFormat, LimitKind, OutputFormat,
    ScrollSpeedMode, WriteOptions, convert_reader_to_writer,
};

fn extract_move_y(line: &str) -> (i32, i32) {
    let start = line.find("\\move(").expect("expected \\move tag") + "\\move(".len();
    let end = line[start..].find(')').expect("closing ')' for \\move") + start;
    let coords: Vec<i32> = line[start..end]
        .split(',')
        .map(|part| part.parse::<i32>().expect("integer move coordinate"))
        .collect();
    assert_eq!(coords.len(), 4);
    (coords[1], coords[3])
}

#[test]
fn long_multibyte_danmaku_and_1ms_xml_json_vs_ass_precision() {
    let long_text = format!("a{}{}", "长".repeat(450), " 空 格".repeat(40));
    assert!(long_text.len() > 1500);

    let xml_input = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<i>\n  <d p=\"12.994,1,25,16777215,1700000000,0,101,1\">second_ms</d>\n  <d p=\"12.991,1,25,16777215,1700000000,0,102,2\">first_ms</d>\n  <d p=\"30.000,1,25,16777215,1700000000,0,103,3\">{long_text}</d>\n</i>\n"
    );

    let config = Config::builder()
        .scroll_speed(ScrollSpeedMode::ConstantDuration)
        .build()
        .unwrap();

    // 1. XML -> ASS: no 1023-byte buffer truncation or split UTF-8/escapes, and sub-centisecond
    // chronological order places `12.991` on `y = 0` and `12.994` on `y = 38`.
    let mut ass_buf = Vec::new();
    let ass_report = convert_reader_to_writer(
        xml_input.as_bytes(),
        InputFormat::Xml,
        &mut ass_buf,
        OutputFormat::Ass,
        &config,
    )
    .unwrap();
    assert_eq!(ass_report.stats.total_parsed, 3);
    assert_eq!(ass_report.stats.active_danmaku, 3);

    let ass_out = String::from_utf8(ass_buf).expect("ASS output must be valid UTF-8");
    assert!(!ass_out.contains('\u{FFFD}'));
    let expected_ass_long = format!("a{}{}", "长".repeat(450), "\\h空\\h格".repeat(40));
    assert!(
        ass_out.contains(&expected_ass_long),
        "long multi-byte danmaku must survive intact without 1023-byte truncation"
    );

    let first_line = ass_out
        .lines()
        .find(|line| line.starts_with("Dialogue:") && line.ends_with("first_ms"))
        .expect("Dialogue line for 12.991ms item");
    let second_line = ass_out
        .lines()
        .find(|line| line.starts_with("Dialogue:") && line.ends_with("second_ms"))
        .expect("Dialogue line for 12.994ms item");
    assert!(first_line.contains(",0:00:12.99,0:00:24.99,R2L,"));
    assert!(second_line.contains(",0:00:12.99,0:00:24.99,R2L,"));
    assert_eq!(extract_move_y(first_line), (0, 0));
    assert_eq!(extract_move_y(second_line), (38, 38));

    // 2. XML -> XML: preserves exact 1ms timestamps (`12.991` and `12.994`) in chronological order.
    let mut xml_buf = Vec::new();
    convert_reader_to_writer(
        xml_input.as_bytes(),
        InputFormat::Xml,
        &mut xml_buf,
        OutputFormat::Xml,
        &config,
    )
    .unwrap();
    let xml_out = String::from_utf8(xml_buf).unwrap();
    let xml_pos_991 = xml_out
        .find("<d p=\"12.991,")
        .expect("12.991ms preserved in XML export");
    let xml_pos_994 = xml_out
        .find("<d p=\"12.994,")
        .expect("12.994ms preserved in XML export");
    assert!(xml_pos_991 < xml_pos_994);
    assert!(xml_out.contains(&long_text));

    // 3. XML -> JSON: preserves exact 1ms timestamps (`12.991` and `12.994`) in chronological order.
    let mut json_buf = Vec::new();
    convert_reader_to_writer(
        xml_input.as_bytes(),
        InputFormat::Xml,
        &mut json_buf,
        OutputFormat::Json,
        &config,
    )
    .unwrap();
    let json_val: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
    let records = json_val[2].as_array().unwrap();
    assert_eq!(records.len(), 3);
    assert!(records[0]["c"].as_str().unwrap().starts_with("12.991,"));
    assert_eq!(records[0]["m"].as_str().unwrap(), "first_ms");
    assert!(records[1]["c"].as_str().unwrap().starts_with("12.994,"));
    assert_eq!(records[1]["m"].as_str().unwrap(), "second_ms");
    assert_eq!(records[2]["m"].as_str().unwrap(), long_text);
}

#[test]
fn same_timestamp_burst_cascades_across_all_tracks_in_unlimited_mode() {
    let mut xml_input = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<i>\n");
    for i in 0..30 {
        let _ = writeln!(
            xml_input,
            "  <d p=\"0.000,1,25,16777215,1700000000,0,100,{seq}\">弹幕{i:02}</d>",
            seq = i + 1,
        );
    }
    xml_input.push_str("</i>\n");

    let config = Config::builder()
        .resolution(320, 180)
        .font("Microsoft YaHei", 26)
        .density(DensityMode::Unlimited)
        .show_msgbox(false)
        .build()
        .unwrap();

    let converter = Converter::new(config).unwrap();
    let mut ass_buf = Vec::new();
    let report = converter
        .convert_to_writer(
            xml_input.as_bytes(),
            InputFormat::Xml,
            &mut ass_buf,
            OutputFormat::Ass,
        )
        .unwrap();
    assert_eq!(report.stats.active_danmaku, 30);

    let ass_out = String::from_utf8(ass_buf).unwrap();
    let mut per_track_counts: BTreeMap<i32, usize> = BTreeMap::new();
    for line in ass_out.lines().filter(|l| l.starts_with("Dialogue:")) {
        let (y1, y2) = extract_move_y(line);
        assert_eq!(y1, y2);
        *per_track_counts.entry(y1).or_insert(0) += 1;
    }

    let expected: BTreeMap<i32, usize> =
        BTreeMap::from([(0, 5), (26, 5), (52, 5), (78, 5), (104, 5), (130, 5)]);
    assert_eq!(per_track_counts, expected);
}

#[test]
fn resource_limits_and_fast_fail_output_exists() {
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<i>\n  <d p=\"1.000,1,25,16777215,0,0,1,1\">hello world</d>\n  <d p=\"2.000,1,25,16777215,0,0,2,2\">second item</d>\n</i>\n";

    // 1. Exact `max_input_bytes == xml.len()` succeeds, while `xml.len() - 1` fails.
    let mut exact_input_cfg = Config::default();
    exact_input_cfg.parse.limits.max_input_bytes = xml.len() as u64;
    let exact_conv = Converter::new(exact_input_cfg).unwrap();
    let mut ok_sink = Vec::new();
    let ok_report = exact_conv
        .convert_to_writer(
            xml.as_bytes(),
            InputFormat::Xml,
            &mut ok_sink,
            OutputFormat::Ass,
        )
        .unwrap();
    assert_eq!(ok_report.stats.total_parsed, 2);

    let mut short_input_cfg = Config::default();
    let short_limit = xml.len() as u64 - 1;
    short_input_cfg.parse.limits.max_input_bytes = short_limit;
    let short_conv = Converter::new(short_input_cfg).unwrap();
    let mut err_sink = Vec::new();
    let input_err = short_conv
        .convert_to_writer(
            xml.as_bytes(),
            InputFormat::Xml,
            &mut err_sink,
            OutputFormat::Ass,
        )
        .unwrap_err();
    assert!(
        matches!(
            input_err,
            Error::ResourceLimitExceeded {
                kind: LimitKind::InputBytes,
                limit,
            } if limit == short_limit
        ),
        "expected ResourceLimitExceeded(InputBytes), got {input_err:?}"
    );

    // 2. `max_arena_bytes` exceeded fails with `ResourceLimitExceeded` (11 + 11 = 22 > 15).
    let mut arena_cfg = Config::default();
    arena_cfg.parse.limits.max_arena_bytes = 15;
    let arena_conv = Converter::new(arena_cfg).unwrap();
    let arena_err = arena_conv
        .convert_to_writer(
            xml.as_bytes(),
            InputFormat::Xml,
            &mut Vec::new(),
            OutputFormat::Ass,
        )
        .unwrap_err();
    assert!(
        matches!(
            arena_err,
            Error::ResourceLimitExceeded {
                kind: LimitKind::ArenaBytes,
                limit: 15,
            }
        ),
        "expected ResourceLimitExceeded(ArenaBytes), got {arena_err:?}"
    );

    // 3. `max_items` exceeded fails with `ResourceLimitExceeded` (2 > 1).
    let mut items_cfg = Config::default();
    items_cfg.parse.limits.max_items = 1;
    let items_conv = Converter::new(items_cfg).unwrap();
    let items_err = items_conv
        .convert_to_writer(
            xml.as_bytes(),
            InputFormat::Xml,
            &mut Vec::new(),
            OutputFormat::Ass,
        )
        .unwrap_err();
    assert!(
        matches!(
            items_err,
            Error::ResourceLimitExceeded {
                kind: LimitKind::Items,
                limit: 1,
            }
        ),
        "expected ResourceLimitExceeded(Items), got {items_err:?}"
    );

    // 4. `convert_files` with `overwrite = false` onto an existing destination fails immediately
    // with `OutputExists` before attempting to open a missing input file.
    let dir = tempfile::tempdir().unwrap();
    let missing_input = dir.path().join("does_not_exist.xml");
    let existing_output = dir.path().join("existing.ass");
    std::fs::write(&existing_output, b"keep existing").unwrap();

    let converter = Converter::default();
    let exists_err = converter
        .convert_files(
            &[InputFile::new(&missing_input)],
            &existing_output,
            WriteOptions::new().overwrite(false),
        )
        .unwrap_err();
    assert!(
        matches!(exists_err, Error::OutputExists(ref p) if p == &existing_output),
        "expected pre-parse OutputExists fast-fail, got {exists_err:?}"
    );
    assert_eq!(std::fs::read(&existing_output).unwrap(), b"keep existing");
}
