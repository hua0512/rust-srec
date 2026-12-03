//! Command-line danmaku converter compatible with DanmakuFactory.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use danmaku::cli::{self, CliAction};
use danmaku::{Config, Converter, Error};

fn main() -> ExitCode {
    let default_cfg = default_config_path();
    match run_with_default_config(std::env::args().skip(1), default_cfg.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn default_config_path() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|dir| dir.join("DanmakuFactoryConfig.json"))
    })
}

fn run_with_default_config<I, S>(args: I, default_config_file: Option<&Path>) -> anyhow::Result<()>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    match cli::parse_args(args, default_config_file)? {
        CliAction::Help => {
            print!("{}", help_text());
            Ok(())
        }
        CliAction::Version => {
            println!(
                "danmaku {} (DanmakuFactory-compatible)",
                env!("CARGO_PKG_VERSION")
            );
            Ok(())
        }
        CliAction::Convert(mut inv) => {
            if !inv.ignore_warnings {
                for warning in &inv.warnings {
                    eprintln!("warning: {warning}");
                }
            }

            if let Some(ref save_path) = inv.save_config_to {
                cli::save_config_file(save_path, &inv.config, inv.blacklist_path.as_deref())?;
                println!("Saved config -> {}", save_path.display());
            }

            if inv.show_config {
                print_config_summary(&inv.config, inv.blacklist_path.as_deref());
            }

            if inv.inputs.is_empty() {
                return Ok(());
            }

            if !inv.write_options.overwrite && inv.output_path.symlink_metadata().is_ok() {
                return Err(Error::OutputExists(inv.output_path).into());
            }

            if let Some(ref bp) = inv.blacklist_path {
                inv.config.filter.extend_from_file(bp)?;
            }

            let converter = Converter::new(inv.config)?;
            let report =
                converter.convert_files(&inv.inputs, &inv.output_path, inv.write_options)?;

            if !inv.ignore_warnings {
                for warning in &report.warnings {
                    eprintln!("warning: {warning}");
                }
            }

            let stats = report.stats;
            println!(
                "Converted {} danmaku (active: {}, blocked: {}, msgbox: {}) -> {}",
                stats.total_parsed,
                stats.active_danmaku,
                stats.blocked_danmaku,
                stats.msgbox_rendered,
                inv.output_path.display()
            );

            Ok(())
        }
    }
}

/// Return formatted CLI help text covering DanmakuFactory-compatible options and extensions.
fn help_text() -> &'static str {
    concat!(
        "danmaku - High-performance DanmakuFactory-compatible danmaku converter\n",
        "\n",
        "USAGE:\n",
        "    danmaku -i [format] <input>... -o [format] <output> [OPTIONS]\n",
        "\n",
        "INPUT / OUTPUT:\n",
        "    -i, --input [xml|json|ass] <file>...    Input file(s), optionally preceded by format\n",
        "    -o, --output [ass|xml|json] <file>      Output file, optionally preceded by format\n",
        "    -t, --timeshift <seconds>...            Time shift (1 value for all, or 1 per input)\n",
        "    -c, --config [file...]                  Load JSON config file(s), or print active config\n",
        "        --save [file]                       Save effective config (default: DanmakuFactoryConfig.json)\n",
        "        --force                             Overwrite existing output file\n",
        "        --ignore-warnings                   Suppress non-fatal CLI warnings\n",
        "\n",
        "CANVAS & LAYOUT:\n",
        "    -r, --resolution <WxH | W H>            Canvas resolution (default: 1920x1080)\n",
        "    -x, --resx <pixels>                     Canvas width\n",
        "    -y, --resy <pixels>                     Canvas height\n",
        "        --displayarea <0.0..=1.0>           Usable vertical display fraction (default: 1.0)\n",
        "        --scrollarea <0.0..=1.0>            Usable vertical scrolling fraction (default: 1.0)\n",
        "    -s, --scrolltime <seconds>              Scrolling danmaku duration (default: 12.0)\n",
        "    -f, --fixtime <seconds>                 Fixed danmaku duration (default: 5.0)\n",
        "        --scroll-speed <smooth|constant>    Scrolling velocity curve (default: smooth)\n",
        "    -d, --density <-1|0|N>                  -1: no overlap, 0: unlimited, >0: max active\n",
        "        --line-spacing <pixels>             Extra vertical spacing between tracks (may be negative)\n",
        "        --top-margin <pixels>               Extra top margin for R2L/L2R/TOP tracks\n",
        "        --bottom-margin <pixels>            Extra bottom margin for BOTTOM tracks\n",
        "\n",
        "TYPOGRAPHY & STYLE:\n",
        "    -S, --fontsize <pixels>                 Baseline font height (default: 38)\n",
        "        --font-size-strict [true|false]     Force all normal danmaku to baseline size 25\n",
        "        --font-size-norm [true|false]       Normalize sizes when out-of-range sizes appear\n",
        "    -N, --fontname <name>                   Font family name (default: Microsoft YaHei)\n",
        "    -O, --opacity <1..=255>                 Text opacity (default: 180)\n",
        "    -L, --outline <0.0..=4.0>               Outline thickness (default: 0.0)\n",
        "        --outline-blur <0.0..=100.0>        Outline Gaussian blur radius (default: 0.0)\n",
        "        --outline-opacity <0..=255>         Outline opacity (default: 255)\n",
        "    -D, --shadow <0.0..=4.0>                Drop shadow depth (default: 1.0)\n",
        "    -B, --bold [true|false]                 Enable bold text weight\n",
        "\n",
        "FILTERING, MSGBOX & STATS:\n",
        "    -b, --blockmode <flags>                 Block flags: L2R,R2L,TOP,BOTTOM,SPECIAL,COLOR,REPEAT,null\n",
        "        --statmode <flags>                  Stats overlay: TABLE,HISTOGRAM,null\n",
        "        --saveblocked [true|false]          Emit blocked danmaku as ASS Comment lines (default: true)\n",
        "        --showusernames [true|false]        Prefix normal danmaku with sender usernames\n",
        "        --showmsgbox [true|false]           Render SuperChat/Gift/Guard message box (default: true)\n",
        "        --msgboxsize <WxH | W H>            Message box dimensions (default: 500x1080)\n",
        "        --msgboxpos <XxY | X Y>             Message box top-left coordinates (default: 20 0)\n",
        "        --msgboxfontsize <pixels>           Message box font size (default: 38)\n",
        "        --msgboxduration <seconds>          Override message box card duration (0 = per-event)\n",
        "        --giftminprice <yuan>               Minimum gift/SC price in CNY yuan (default: 0.0)\n",
        "        --blacklist <path>                  Newline-delimited blacklist file\n",
        "        --blacklist-regex [true|false]      Interpret blacklist lines as regular expressions\n",
        "\n",
        "ENHANCEMENTS & INFO:\n",
        "        --width-mode <proportional|legacy>  Text width measurement mode (default: proportional)\n",
        "        --strict [true|false]               Reject truncated or malformed input files\n",
        "        --sc-price-unit <auto|yuan|milliyuan> SuperChat price unit interpretation (default: auto)\n",
        "    -h, --help                              Show this help message\n",
        "    -v, -V, --version                       Show version information\n",
    )
}

fn print_config_summary(config: &Config, blacklist_path: Option<&Path>) {
    println!("Active configuration:");
    println!(
        "  resolution: {} (display_area={}, scroll_area={}, margins=top:{}/bottom:{})",
        config.canvas.resolution,
        config.canvas.display_area,
        config.canvas.scroll_area,
        config.canvas.top_margin,
        config.canvas.bottom_margin
    );
    println!(
        "  typography: font='{}' size={} opacity={} outline={} (blur={}, opacity={}) shadow={} bold={}",
        config.typography.font_name,
        config.typography.font_size,
        config.typography.opacity,
        config.typography.outline,
        config.typography.outline_blur,
        config.typography.outline_opacity,
        config.typography.shadow,
        config.typography.bold
    );
    println!(
        "  scroll: scroll_time={}s fix_time={}s speed_mode={} density={} line_spacing={} width_mode={} usernames={} save_blocked={}",
        config.scroll.scroll_time.as_secs_f64(),
        config.scroll.fix_time.as_secs_f64(),
        config.scroll.speed_mode,
        config.scroll.density.to_legacy_int(),
        config.scroll.line_spacing,
        config.scroll.width_mode,
        config.scroll.show_usernames,
        config.output.save_blocked
    );
    println!(
        "  msgbox: enabled={} size={} pos=({}, {}) font_size={} duration={}s gift_min_price={}",
        config.msgbox.enabled,
        config.msgbox.size,
        config.msgbox.pos.x,
        config.msgbox.pos.y,
        config.msgbox.font_size,
        config
            .msgbox
            .duration_override
            .map_or(0.0, |d| d.as_secs_f64()),
        config.msgbox.gift_min_price
    );
    println!(
        "  filters: block_rules={:?} stat_mode={:?} blacklist={:?} regex={}",
        config.filter.block_rules,
        config.output.stat_mode,
        blacklist_path,
        config.filter.blacklist_regex
    );
}
