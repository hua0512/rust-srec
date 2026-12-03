use std::fmt::Write as _;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use danmaku::{
    BlockRules, Config, Converter, DensityMode, InputFormat, OutputFormat, StatFlags, WidthMode,
};

fn build_synthetic_xml(count: usize, mixed_sizes: bool) -> Vec<u8> {
    let mut xml = String::with_capacity(count * 96 + 128);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<i>\n");
    for i in 0..count {
        let ts = (i as f64) * 0.035;
        if i % 250 == 42 {
            let _ = writeln!(
                xml,
                "  <sc ts=\"{ts:.3}\" user=\"User{u}\" uid=\"{uid}\" price=\"50\" time=\"30\" timestamp=\"1700000000000\">SuperChat 测试醒目留言 message #{i}</sc>",
                u = i % 500,
                uid = 100_000 + (i % 500),
            );
        } else if i % 80 == 7 {
            let _ = writeln!(
                xml,
                "  <gift ts=\"{ts:.3}\" giftname=\"小电视飞船\" giftcount=\"1\" price=\"1245000\" user=\"Gifter{u}\" uid=\"{uid}\" timestamp=\"1700000000000\"></gift>",
                u = i % 40,
                uid = 200_000 + (i % 40),
            );
        } else {
            let mode = match i % 20 {
                0 => 5,
                1 => 4,
                2 => 6,
                _ => 1,
            };
            let size = if mixed_sizes && i % 7 == 0 { 36 } else { 25 };
            let color = if i % 11 == 0 { 0xFF6699 } else { 0xFFFFFF };
            let _ = writeln!(
                xml,
                "  <d p=\"{ts:.3},{mode},{size},{color},1700000000000,0,abcd1234,{id}\" user=\"Chatter{u}\">前方高能预警 23333 Hello World! 🎉 #{bucket}</d>",
                id = i + 1,
                u = i % 1000,
                bucket = i % 300,
            );
        }
    }
    xml.push_str("</i>\n");
    xml.into_bytes()
}

fn bench_conversion(c: &mut Criterion) {
    let mut group = c.benchmark_group("xml_to_ass");
    for &(count, mixed_sizes, label) in &[
        (10_000usize, false, "10k_uniform"),
        (10_000usize, true, "10k_mixed_fontsize"),
        (100_000usize, false, "100k_uniform"),
    ] {
        let payload = build_synthetic_xml(count, mixed_sizes);
        group.throughput(Throughput::Elements(count as u64));

        let mut prop_cfg = Config::default();
        prop_cfg.scroll.width_mode = WidthMode::Proportional;
        prop_cfg.scroll.density = DensityMode::max_active(80).expect("non-zero density");
        prop_cfg.filter.block_rules = BlockRules::REPEAT;
        let prop_conv = Converter::new(prop_cfg).expect("valid benchmark config");

        group.bench_with_input(
            BenchmarkId::new("proportional", label),
            &payload,
            |b, xml| {
                let mut sink = Vec::with_capacity(xml.len() * 2);
                b.iter(|| {
                    sink.clear();
                    prop_conv
                        .convert_to_writer(
                            xml.as_slice(),
                            InputFormat::Xml,
                            &mut sink,
                            OutputFormat::Ass,
                        )
                        .unwrap()
                });
            },
        );

        let mut legacy_stat_cfg = Config::default();
        legacy_stat_cfg.scroll.width_mode = WidthMode::LegacyCompat;
        legacy_stat_cfg.output.stat_mode = StatFlags::HISTOGRAM | StatFlags::TABLE;
        let legacy_stat_conv = Converter::new(legacy_stat_cfg).expect("valid legacy stat config");

        if count == 10_000 && !mixed_sizes {
            group.bench_with_input(
                BenchmarkId::new("legacy_with_stats", label),
                &payload,
                |b, xml| {
                    let mut sink = Vec::with_capacity(xml.len() * 2);
                    b.iter(|| {
                        sink.clear();
                        legacy_stat_conv
                            .convert_to_writer(
                                xml.as_slice(),
                                InputFormat::Xml,
                                &mut sink,
                                OutputFormat::Ass,
                            )
                            .unwrap()
                    });
                },
            );
        }
    }
    group.finish();
}

criterion_group!(benches, bench_conversion);
criterion_main!(benches);
