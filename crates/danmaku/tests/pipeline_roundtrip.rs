use danmaku::{
    Config, Converter, InputFormat, NewItem, NormalMode, OutputFormat, Rgb, StatFlags, Warning,
    convert_file,
};
use tempfile::TempDir;

#[test]
fn rust_srec_truncated_xml_converts_all_features_and_round_trips_across_ass_xml_json() {
    let temp = TempDir::new().unwrap();
    let xml_in = temp.path().join("segment_crashed.xml");
    let ass_out = temp.path().join("segment.ass");
    let xml_rt = temp.path().join("roundtrip.xml");
    let json_rt = temp.path().join("roundtrip.json");
    let ass_rt = temp.path().join("roundtrip_from_json.ass");

    // Realistic `rust-srec` XML lacking `</i>` (crashed writer) and lacking `<BililiveRecorder`:
    // exercises `<sc>` yuan detection via `timestamp`, Mode 2 -> R2L mapping, Mode-7 JSON with
    // `/n` and escaped quotes, `&#128514;` entity decoding, `{tag}` injection defense,
    // 64-bit UID blacklist, same-timestamp + active-window gift combo, and Governor guard duration.
    let raw_xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<i>\n",
        "  <d p=\"1.000,1,25,16777215,1700000001000,0,a1,1\" user=\"Alice{bad}\">Hello &#128514; {\\b1}world</d>\n",
        "  <d p=\"1.200,2,25,16711680,1700000001200,0,a2,2\" user=\"Bob\">Mode2 R2L colored</d>\n",
        "  <d p=\"1.500,5,30,65280,1700000001500,0,a3,3\" uid=\"9000000000123\" user=\"Blocked64\">Should be blocked by 64-bit UID</d>\n",
        "  <d p=\"2.000,7,28,255,1700000002000,0,a4,4\" user=\"SpecUser\">[0.1,0.2,\"1-0.5\",4.5,\"Quote \\\"ok\\\"/nLine2\",15,30,0.8,0.9,1500,200,1,\"SimHei{bad}\",1]</d>\n",
        "  <sc ts=\"2.500\" user=\"SC{User}\" uid=\"42\" price=\"30\" time=\"0\" timestamp=\"1700000002500\">Support stream!</sc>\n",
        "  <gift ts=\"3.000\" giftname=\"Rocket\" giftcount=\"2\" price=\"100000\" user=\"Gifter\" uid=\"88\" timestamp=\"1700000003000\"></gift>\n",
        "  <gift ts=\"3.004\" giftname=\"Rocket\" giftcount=\"3\" price=\"150000\" user=\"Gifter\" uid=\"88\" timestamp=\"1700000003004\"></gift>\n",
        "  <gift ts=\"4.500\" giftname=\"Rocket\" giftcount=\"2\" price=\"100000\" user=\"Gifter\" uid=\"88\" timestamp=\"1700000004500\"></gift>\n",
        "  <guard ts=\"3.000\" user=\"CaptainUser\" uid=\"99\" level=\"1\" count=\"1\"></guard>\n",
    );
    std::fs::write(&xml_in, raw_xml).unwrap();

    let mut cfg = Config::default();
    cfg.output.save_blocked = false;
    cfg.scroll.show_usernames = true;
    cfg.typography.outline = 1.5;
    cfg.typography.outline_blur = 0.8;
    cfg.output.stat_mode = StatFlags::TABLE | StatFlags::HISTOGRAM;
    cfg.filter.blacklist_rules = vec!["<9000000000123>".to_string()];

    let report = convert_file(&xml_in, &ass_out, &cfg).unwrap();
    assert!(
        report.warnings.contains(&Warning::TruncatedInput {
            format: InputFormat::Xml
        }),
        "unclosed <i> stream should surface TruncatedInput warning: {:?}",
        report.warnings
    );
    assert_eq!(
        report.stats.active_danmaku, 3,
        "Alice, Bob, and Mode-7 are active"
    );
    assert_eq!(
        report.stats.blocked_danmaku, 1,
        "64-bit UID item is blocked"
    );
    assert_eq!(
        report.stats.msgbox_rendered, 3,
        "SC + merged Gift combo + Guard"
    );

    let ass_text = std::fs::read_to_string(&ass_out).unwrap();
    assert!(!ass_text.contains('\r'));
    assert!(ass_text.ends_with('\n'));
    // Every event line under [Events] must stay on a single line with >= 9 commas.
    let in_events = ass_text.split("[Events]").nth(1).expect("Events section");
    for line in in_events.lines().skip(1) {
        if line.starts_with("Dialogue:") || line.starts_with("Comment:") {
            assert!(
                line.matches(',').count() >= 9,
                "malformed ASS event line: {line}"
            );
        }
    }

    // `rust-srec` 30 CNY SC is rendered as CNY 30 (not CNY 0), and `{bad}` is neutralized with fullwidth braces.
    assert!(ass_text.contains("SuperChat CNY 30"), "{ass_text}");
    assert!(ass_text.contains("Alice\u{FF5B}bad\u{FF5D}"), "{ass_text}");
    assert!(ass_text.contains("😂"), "&#128514; decoded to UTF-8 emoji");
    // Same-timestamp gifts (2 + 3 = 5) + active combo at 4.5s (+ 2 = 7).
    assert!(ass_text.contains("Rocket\\hx5") || ass_text.contains("Rocket x5"));
    assert!(ass_text.contains("Rocket\\hx7") || ass_text.contains("Rocket x7"));
    // Governor guard card finishes around 8s (3s + 5s default + 250ms exit), never 5.55 hours.
    assert!(!ass_text.contains("5:33:"));
    // Mode-7 survived `save_blocked = false` and converted `/n` to `\N`.
    assert!(ass_text.contains("Quote \"ok\"\\NLine2"), "{ass_text}");
    // Stat table and histogram both rendered even alongside `<sc>`, `<gift>`, `<guard>`.
    assert!(ass_text.contains("danmakuFactory_stat"));
    assert!(ass_text.contains("SPECIAL"));

    // Reverse-parse ASS -> XML -> JSON -> ASS.
    let mut rt_cfg = Config::default();
    rt_cfg.scroll.show_usernames = false;
    let rt_xml_report = convert_file(&ass_out, &xml_rt, &rt_cfg).unwrap();
    assert_eq!(rt_xml_report.stats.active_danmaku, 3);

    let rt_json_report = convert_file(&xml_rt, &json_rt, &rt_cfg).unwrap();
    assert!(rt_json_report.stats.emitted_records >= 2);
    let parsed_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json_rt).unwrap()).expect("valid RFC 8259 JSON");
    assert!(parsed_json.is_array());

    let rt_ass_report = convert_file(&json_rt, &ass_rt, &rt_cfg).unwrap();
    assert_eq!(
        rt_ass_report.stats.active_danmaku, 3,
        "JSON also preserves Mode-7 special danmaku"
    );
}

#[test]
fn pool_safe_mutation_and_lenient_warning_reporting() {
    // Unclosed `<i>` plus 2 malformed `<d>` records (missing `p=` and invalid Mode-7 JSON).
    let lenient_xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<i>\n",
        "  <d user=\"NoAttr\">missing p attribute</d>\n",
        "  <d p=\"2.000,1,25,16777215,0,0,a1,1\">drop_me</d>\n",
        "  <d p=\"3.000,7,25,16777215,0,0,a2,2\">not valid mode7 json</d>\n",
        "  <d p=\"4.000,1,25,16777215,0,0,a3,3\">needs_edit</d>\n",
    );

    let converter = Converter::default();
    let mut pool = converter
        .parse_slice(lenient_xml.as_bytes(), InputFormat::Xml)
        .unwrap();

    assert_eq!(pool.len(), 2);
    assert!(pool.warnings().contains(&Warning::SkippedMalformedRecords {
        format: InputFormat::Xml,
        count: 2,
    }));
    assert!(pool.warnings().contains(&Warning::TruncatedInput {
        format: InputFormat::Xml,
    }));

    // 1. `retain`: filter out undesired items before layout.
    pool.retain(|item| item.text() != "drop_me");
    assert_eq!(pool.len(), 1);

    // 2. `push`: inject a synthetic item earlier than existing timestamps (0.50s < 4.00s).
    pool.push(
        NewItem::normal(500, NormalMode::Top, "injected banner")
            .with_color(Rgb::new(0x00, 0xFF, 0x80))
            .with_user_name("System"),
    )
    .unwrap();
    assert_eq!(pool.len(), 2);

    // 3. `try_for_each_mut`: mutate text (re-interned in arena) and color in place.
    pool.try_for_each_mut(|mut item| {
        if item.text() == "needs_edit" {
            item.set_text("[edited] safe text")?;
            item.set_color(Rgb::new(0xFF, 0x88, 0x00));
        }
        Ok::<(), danmaku::Error>(())
    })
    .unwrap();

    let mut ass_bytes = Vec::new();
    let report = converter
        .write_pool(&mut pool, OutputFormat::Ass, &mut ass_bytes)
        .unwrap();

    assert_eq!(report.stats.skipped_records, 2);
    assert_eq!(report.stats.active_danmaku, 2);
    assert!(report.warnings.contains(&Warning::SkippedMalformedRecords {
        format: InputFormat::Xml,
        count: 2,
    }));
    assert!(report.warnings.contains(&Warning::TruncatedInput {
        format: InputFormat::Xml,
    }));

    let ass = String::from_utf8(ass_bytes).unwrap();
    assert!(!ass.contains("drop_me"));
    assert!(ass.contains("injected\\hbanner"), "{ass}");
    assert!(ass.contains("[edited]\\hsafe\\htext"), "{ass}");
    // BGR for Rgb(0xFF, 0x88, 0x00) is 0088FF.
    assert!(ass.contains("\\c&H0088FF"), "{ass}");
    // `injected banner` at 0.50s must be sorted ahead of `[edited] safe text` at 4.00s.
    let pos_injected = ass.find("0:00:00.50").expect("0.50s timestamp");
    let pos_edited = ass.find("0:00:04.00").expect("4.00s timestamp");
    assert!(pos_injected < pos_edited);
}

#[cfg(feature = "cli")]
#[test]
fn cli_merges_xml_and_legacy_json_with_timeshift_config_and_enforces_no_overwrite() {
    use danmaku::Error;
    use danmaku::cli::{CliAction, parse_args};

    let temp = TempDir::new().unwrap();
    let part1 = temp.path().join("p1.xml");
    let part2 = temp.path().join("p2.json");
    let cfg_path = temp.path().join("legacy.json");
    let out_ass = temp.path().join("merged.ass");

    std::fs::write(
        &part1,
        "<?xml version=\"1.0\"?><i><d p=\"5.0,1,25,16777215\">early white</d><d p=\"6.0,1,25,255\">colored blocked</d></i>",
    )
    .unwrap();
    // Legacy DanmakuFactory JSON with trailing comma before `]]`.
    std::fs::write(
        &part2,
        "[[],[],[\n{\"c\":\"1.0,16777215,5,25,0,0\",\"m\":\"shifted top\"},\n]]",
    )
    .unwrap();
    // Legacy C config with unquoted blockmode identifier array.
    std::fs::write(
        &cfg_path,
        "{ \"resolution\": [1280, 720], \"blockmode\": [COLOR, repeat], \"saveblocked\": false }",
    )
    .unwrap();

    let action = parse_args(
        [
            "-c",
            &cfg_path.to_string_lossy(),
            "-i",
            &part1.to_string_lossy(),
            &part2.to_string_lossy(),
            "-t",
            "-2.0",
            "10.0",
            "-o",
            &out_ass.to_string_lossy(),
            "--fontsize",
            "32",
        ],
        None,
    )
    .unwrap();

    let CliAction::Convert(mut inv) = action else {
        panic!("expected Convert action");
    };
    if let Some(ref bl_path) = inv.blacklist_path {
        inv.config.filter.extend_from_file(bl_path).unwrap();
    }
    let converter = Converter::new(inv.config).unwrap();
    let report = converter
        .convert_files(&inv.inputs, &inv.output_path, inv.write_options)
        .unwrap();
    assert_eq!(report.stats.active_danmaku, 2);
    assert_eq!(report.stats.blocked_danmaku, 1);

    let ass = std::fs::read_to_string(&out_ass).unwrap();
    assert!(ass.contains("PlayResX: 1280"));
    assert!(ass.contains("0:00:03.00")); // 5.0s - 2.0s = 3.0s
    assert!(ass.contains("0:00:11.00")); // 1.0s + 10.0s = 11.0s
    assert!(!ass.contains("colored blocked"));

    // CLI sets `overwrite = false` by default (`--force` omitted), rejecting existing targets.
    let err = converter
        .convert_files(&inv.inputs, &inv.output_path, inv.write_options)
        .unwrap_err();
    assert!(matches!(err, Error::OutputExists(_)), "{err:?}");
}
