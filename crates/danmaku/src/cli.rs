//! DanmakuFactory-compatible CLI argument parsing and JSON config file support (`feature = "cli"`).

mod config_file;

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

pub use self::config_file::{merge_config_file, save_config_file};
use crate::config::{
    BlockRules, Config, DensityMode, ParseMode, Point, Resolution, ScPriceUnit, ScrollSpeedMode,
    StatFlags, WidthMode, WriteOptions, optional_duration_from_secs, parse_i32_pair_str,
    parse_u32_pair_str, positive_duration_from_secs,
};
use crate::error::{Error, Warning};
use crate::model::{InputFile, InputFormat, OutputFormat, TimeOffset};

/// Result alias for [`CliError`].
pub type CliResult<T> = std::result::Result<T, CliError>;

/// Errors produced when parsing CLI flags or merging CLI configuration files.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// Invalid CLI flag, value, or argument sequence.
    #[error("invalid CLI arguments: {0}")]
    InvalidArgs(String),

    /// Underlying configuration, validation, or I/O failure.
    #[error(transparent)]
    Danmaku(#[from] Error),
}

/// Action requested by parsed CLI arguments.
#[derive(Debug, Clone)]
pub enum CliAction {
    /// Print `--help` usage text.
    Help,
    /// Print `--version` / `--check-version-*` banner.
    Version,
    /// Run a conversion job (and/or inspect/save config).
    Convert(Box<CliInvocation>),
}

/// Complete resolved CLI invocation parameters.
#[derive(Debug, Clone)]
pub struct CliInvocation {
    /// Input files and per-file format/time-offset settings.
    pub inputs: Vec<InputFile>,
    /// Output destination file path.
    pub output_path: PathBuf,
    /// Output write options (`format`, `overwrite`, `atomic`).
    pub write_options: WriteOptions,
    /// Effective conversion configuration after merging config files and CLI flags.
    pub config: Config,
    /// Optional external newline-delimited blacklist file path resolved from config/CLI.
    pub blacklist_path: Option<PathBuf>,
    /// Optional config JSON path to persist when `--save` is set.
    pub save_config_to: Option<PathBuf>,
    /// Whether to print active configuration before converting (`-c` / `--config`).
    pub show_config: bool,
    /// Whether interactive warnings/prompts are suppressed (`--ignore-warnings`).
    pub ignore_warnings: bool,
    /// Non-fatal CLI diagnostics collected while parsing (e.g. deprecated flags).
    pub warnings: Vec<Warning>,
}

/// Parse DanmakuFactory-compatible CLI arguments (excluding `argv[0]`).
///
/// Pass `default_config_file` (`Some(&path)`) when the caller wants to merge an implicit
/// `DanmakuFactoryConfig.json` (e.g. resolved beside the binary in `danmaku-cli`), or `None`
/// for hermetic in-process argument parsing.
pub fn parse_args<I, S>(args: I, default_config_file: Option<&Path>) -> CliResult<CliAction>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let tokens: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    if tokens.is_empty() {
        return Ok(CliAction::Help);
    }

    // Check help/version probes first so `--help`, `--version`, and standalone
    // GUI `--check-version*` probes succeed without `-i`/`-o`.
    for token in &tokens {
        if token == "-h" || token == "--help" {
            return Ok(CliAction::Help);
        }
        if token == "-v" || token == "-V" || token == "--version" {
            return Ok(CliAction::Version);
        }
    }
    if tokens.iter().all(|t| t.starts_with("--check-version")) {
        return Ok(CliAction::Version);
    }

    let mut inputs: Vec<InputFile> = Vec::new();
    let mut output_path: Option<PathBuf> = None;
    let mut output_format: Option<OutputFormat> = None;
    let mut time_offsets: Vec<TimeOffset> = Vec::new();
    let mut save_config_to: Option<PathBuf> = None;
    let mut show_config = false;
    let mut parsed = ParsedFlags::default();

    let mut idx = 0;
    while idx < tokens.len() {
        let token = &tokens[idx];
        idx += 1;
        let (flag, inline) = split_long_inline(token);

        match flag {
            "-i" | "--input" => {
                let before = inputs.len();
                if let Some(val) = inline {
                    if val.is_empty() {
                        return Err(CliError::InvalidArgs(
                            "option '--input' requires a file path".to_string(),
                        ));
                    }
                    inputs.push(InputFile::new(val));
                } else {
                    while idx < tokens.len() && !tokens[idx].starts_with('-') {
                        let tok = &tokens[idx];
                        if let Ok(fmt) = InputFormat::from_str(tok) {
                            if idx + 1 < tokens.len() && !tokens[idx + 1].starts_with('-') {
                                let path = &tokens[idx + 1];
                                inputs.push(InputFile::new(path).with_format(fmt));
                                idx += 2;
                                continue;
                            }
                            if !Path::new(tok).exists() {
                                return Err(CliError::InvalidArgs(format!(
                                    "input format '{tok}' specified without a following file path"
                                )));
                            }
                        }
                        inputs.push(InputFile::new(tok));
                        idx += 1;
                    }
                }
                if inputs.len() == before {
                    return Err(CliError::InvalidArgs(format!(
                        "option '{flag}' requires at least one input file"
                    )));
                }
            }
            "-o" | "--output" => {
                if let Some(val) = inline {
                    if val.is_empty() {
                        return Err(CliError::InvalidArgs(
                            "option '--output' requires a file path".to_string(),
                        ));
                    }
                    output_format = None;
                    output_path = Some(PathBuf::from(val));
                } else {
                    if idx >= tokens.len() || tokens[idx].starts_with('-') {
                        return Err(CliError::InvalidArgs(format!(
                            "option '{flag}' requires an output file path"
                        )));
                    }
                    let first = &tokens[idx];
                    if let Ok(fmt) = OutputFormat::from_str(first) {
                        if idx + 1 < tokens.len() && !tokens[idx + 1].starts_with('-') {
                            output_format = Some(fmt);
                            output_path = Some(PathBuf::from(&tokens[idx + 1]));
                            idx += 2;
                        } else {
                            return Err(CliError::InvalidArgs(format!(
                                "output format '{first}' specified without a following file path"
                            )));
                        }
                    } else {
                        output_format = None;
                        output_path = Some(PathBuf::from(first));
                        idx += 1;
                    }
                }
            }
            "-t" | "--timeshift" => {
                let before = time_offsets.len();
                if let Some(val) = inline {
                    let secs = parse_finite_f64(flag, val)?;
                    let offset = TimeOffset::try_from_secs_f64(secs).map_err(map_err_to_cli)?;
                    time_offsets.push(offset);
                } else {
                    while idx < tokens.len() {
                        let tok = &tokens[idx];
                        if let Some(secs) = try_parse_finite_f64(tok) {
                            let offset =
                                TimeOffset::try_from_secs_f64(secs).map_err(map_err_to_cli)?;
                            time_offsets.push(offset);
                            idx += 1;
                        } else {
                            break;
                        }
                    }
                }
                if time_offsets.len() == before {
                    return Err(CliError::InvalidArgs(format!(
                        "option '{flag}' requires at least one numeric time shift value"
                    )));
                }
            }
            "-c" | "--config" => {
                if let Some(val) = inline {
                    if val.is_empty() {
                        show_config = true;
                    } else {
                        parsed.config_files.push(PathBuf::from(val));
                    }
                } else {
                    let before = parsed.config_files.len();
                    while idx < tokens.len() && !tokens[idx].starts_with('-') {
                        parsed.config_files.push(PathBuf::from(&tokens[idx]));
                        idx += 1;
                    }
                    if parsed.config_files.len() == before {
                        show_config = true;
                    }
                }
            }
            "--show-config" => {
                show_config = true;
            }
            "--save" => {
                if let Some(val) = inline {
                    if val.is_empty() {
                        save_config_to = Some(default_save_path(default_config_file));
                    } else {
                        save_config_to = Some(PathBuf::from(val));
                    }
                } else if idx < tokens.len() && !tokens[idx].starts_with('-') {
                    save_config_to = Some(PathBuf::from(&tokens[idx]));
                    idx += 1;
                } else {
                    save_config_to = Some(default_save_path(default_config_file));
                }
            }
            _ => {
                parse_config_option(flag, inline, &tokens, &mut idx, &mut parsed)?;
            }
        }
    }

    // Apply time offsets once all inputs are known.
    if !time_offsets.is_empty() && !inputs.is_empty() {
        if time_offsets.len() == 1 {
            let offset = time_offsets[0];
            for input in &mut inputs {
                input.time_offset = offset;
            }
        } else if time_offsets.len() == inputs.len() {
            for (input, offset) in inputs.iter_mut().zip(time_offsets.iter().copied()) {
                input.time_offset = offset;
            }
        } else {
            return Err(CliError::InvalidArgs(format!(
                "timeshift count ({}) must be 1 or match input count ({})",
                time_offsets.len(),
                inputs.len()
            )));
        }
    }

    // Validate input/output completeness unless this is a pure `--save` / `-c` config command.
    let config_only =
        inputs.is_empty() && output_path.is_none() && (save_config_to.is_some() || show_config);
    if !config_only {
        if inputs.is_empty() {
            return Err(CliError::InvalidArgs(
                "missing required input file (-i / --input)".to_string(),
            ));
        }
        if output_path.is_none() {
            return Err(CliError::InvalidArgs(
                "missing required output file (-o / --output)".to_string(),
            ));
        }
    }

    // Assemble effective config with strict precedence:
    // defaults -> `default_config_file` -> `-c` files in order -> CLI flags.
    let mut config = Config::default();
    let mut blacklist_path: Option<PathBuf> = None;
    let mut write_options = WriteOptions::new()
        .maybe_format(output_format)
        .overwrite(false);

    if let Some(default_path) = default_config_file
        && default_path.is_file()
    {
        config_file::merge_config_file(default_path, &mut config, &mut blacklist_path)?;
    }

    for cfg_path in &parsed.config_files {
        config_file::merge_config_file(cfg_path, &mut config, &mut blacklist_path)?;
    }

    for op in parsed.ops {
        op.apply(&mut config, &mut blacklist_path, &mut write_options);
    }

    config.validate()?;

    Ok(CliAction::Convert(Box::new(CliInvocation {
        inputs,
        output_path: output_path.unwrap_or_default(),
        write_options,
        config,
        blacklist_path,
        save_config_to,
        show_config,
        ignore_warnings: parsed.ignore_warnings,
        warnings: parsed.warnings,
    })))
}

/// Apply extra DanmakuFactory CLI option flags (such as `extra_args` in processor presets)
/// onto an existing [`Config`] and `blacklist_path`, returning any non-fatal [`Warning`]s.
pub fn apply_flags<I, S>(
    config: &mut Config,
    blacklist_path: &mut Option<PathBuf>,
    flags: I,
) -> CliResult<Vec<Warning>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let tokens: Vec<String> = flags.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let mut parsed = ParsedFlags::default();
    let mut idx = 0;

    while idx < tokens.len() {
        let token = &tokens[idx];
        idx += 1;
        let (flag, inline) = split_long_inline(token);

        match flag {
            "-c" | "--config" => {
                if let Some(val) = inline {
                    if !val.is_empty() {
                        parsed.config_files.push(PathBuf::from(val));
                    }
                } else {
                    while idx < tokens.len() && !tokens[idx].starts_with('-') {
                        parsed.config_files.push(PathBuf::from(&tokens[idx]));
                        idx += 1;
                    }
                }
            }
            _ => {
                parse_config_option(flag, inline, &tokens, &mut idx, &mut parsed)?;
            }
        }
    }

    for cfg_path in &parsed.config_files {
        config_file::merge_config_file(cfg_path, config, blacklist_path)?;
    }
    let mut dummy_write = WriteOptions::new();
    for op in parsed.ops {
        op.apply(config, blacklist_path, &mut dummy_write);
    }
    config.validate()?;
    Ok(parsed.warnings)
}

#[derive(Default)]
struct ParsedFlags {
    config_files: Vec<PathBuf>,
    ops: Vec<ConfigOp>,
    ignore_warnings: bool,
    warnings: Vec<Warning>,
}

enum ConfigOp {
    Resolution(Resolution),
    ResX(u32),
    ResY(u32),
    DisplayArea(f64),
    ScrollArea(f64),
    ScrollTime(Duration),
    FixTime(Duration),
    ScrollSpeed(ScrollSpeedMode),
    Density(DensityMode),
    LineSpacing(i32),
    TopMargin(i32),
    BottomMargin(i32),
    FontSize(u32),
    FontSizeStrict(bool),
    FontSizeNorm(bool),
    FontName(String),
    Opacity(u8),
    Outline(f64),
    OutlineBlur(f64),
    OutlineOpacity(u8),
    Shadow(f64),
    Bold(bool),
    SaveBlocked(bool),
    ShowUsernames(bool),
    ShowMsgBox(bool),
    MsgBoxSize(Resolution),
    MsgBoxPos(Point),
    MsgBoxFontSize(u32),
    MsgBoxDuration(Option<Duration>),
    GiftMinPrice(f64),
    BlockRules(BlockRules),
    StatMode(StatFlags),
    Blacklist(Option<PathBuf>),
    BlacklistRegex(bool),
    Overwrite(bool),
    WidthMode(WidthMode),
    ParseMode(ParseMode),
    ScPriceUnit(ScPriceUnit),
}

impl ConfigOp {
    fn apply(
        self,
        config: &mut Config,
        blacklist_path: &mut Option<PathBuf>,
        write_options: &mut WriteOptions,
    ) {
        match self {
            Self::Resolution(res) => config.canvas.resolution = res,
            Self::ResX(w) => config.canvas.resolution.width = w,
            Self::ResY(h) => config.canvas.resolution.height = h,
            Self::DisplayArea(v) => config.canvas.display_area = v,
            Self::ScrollArea(v) => config.canvas.scroll_area = v,
            Self::ScrollTime(d) => config.scroll.scroll_time = d,
            Self::FixTime(d) => config.scroll.fix_time = d,
            Self::ScrollSpeed(mode) => config.scroll.speed_mode = mode,
            Self::Density(d) => config.scroll.density = d,
            Self::LineSpacing(v) => config.scroll.line_spacing = v,
            Self::TopMargin(v) => config.canvas.top_margin = v,
            Self::BottomMargin(v) => config.canvas.bottom_margin = v,
            Self::FontSize(v) => config.typography.font_size = v,
            Self::FontSizeStrict(v) => config.typography.font_size_strict = v,
            Self::FontSizeNorm(v) => config.typography.font_size_norm = v,
            Self::FontName(v) => config.typography.font_name = v,
            Self::Opacity(v) => config.typography.opacity = v,
            Self::Outline(v) => config.typography.outline = v,
            Self::OutlineBlur(v) => config.typography.outline_blur = v,
            Self::OutlineOpacity(v) => config.typography.outline_opacity = v,
            Self::Shadow(v) => config.typography.shadow = v,
            Self::Bold(v) => config.typography.bold = v,
            Self::SaveBlocked(v) => config.output.save_blocked = v,
            Self::ShowUsernames(v) => config.scroll.show_usernames = v,
            Self::ShowMsgBox(v) => config.msgbox.enabled = v,
            Self::MsgBoxSize(sz) => config.msgbox.size = sz,
            Self::MsgBoxPos(pos) => config.msgbox.pos = pos,
            Self::MsgBoxFontSize(v) => config.msgbox.font_size = v,
            Self::MsgBoxDuration(d) => config.msgbox.duration_override = d,
            Self::GiftMinPrice(v) => config.msgbox.gift_min_price = v,
            Self::BlockRules(rules) => config.filter.block_rules = rules,
            Self::StatMode(flags) => config.output.stat_mode = flags,
            Self::Blacklist(path) => *blacklist_path = path,
            Self::BlacklistRegex(v) => config.filter.blacklist_regex = v,
            Self::Overwrite(v) => write_options.overwrite = v,
            Self::WidthMode(mode) => config.scroll.width_mode = mode,
            Self::ParseMode(mode) => config.parse.mode = mode,
            Self::ScPriceUnit(unit) => config.parse.sc_price_unit = unit,
        }
    }
}

fn parse_config_option(
    flag: &str,
    inline: Option<&str>,
    tokens: &[String],
    idx: &mut usize,
    out: &mut ParsedFlags,
) -> CliResult<()> {
    match flag {
        "-r" | "--resolution" => {
            let res = parse_u32_pair_arg(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::Resolution(res));
        }
        "-x" | "--resx" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::ResX(parse_u32_arg(flag, val)?));
        }
        "-y" | "--resy" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::ResY(parse_u32_arg(flag, val)?));
        }
        "--displayarea" | "--display-area" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::DisplayArea(parse_finite_f64(flag, val)?));
        }
        "--scrollarea" | "--scroll-area" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::ScrollArea(parse_finite_f64(flag, val)?));
        }
        "-s" | "--scrolltime" | "--scroll-time" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let secs = parse_finite_f64(flag, val)?;
            let dur = positive_duration_from_secs(flag, secs).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::ScrollTime(dur));
        }
        "-f" | "--fixtime" | "--fix-time" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let secs = parse_finite_f64(flag, val)?;
            let dur = positive_duration_from_secs(flag, secs).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::FixTime(dur));
        }
        "--scroll-speed" | "--scrollspeed" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let mode = ScrollSpeedMode::from_str(val).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::ScrollSpeed(mode));
        }
        "-d" | "--density" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let raw = parse_i32_arg(flag, val)?;
            let mode = DensityMode::from_legacy_int(raw)?;
            out.ops.push(ConfigOp::Density(mode));
        }
        "--line-spacing" | "--linespacing" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::LineSpacing(parse_i32_arg(flag, val)?));
        }
        "--top-margin" | "--topmargin" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::TopMargin(parse_i32_arg(flag, val)?));
        }
        "--bottom-margin" | "--bottommargin" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::BottomMargin(parse_i32_arg(flag, val)?));
        }
        "-S" | "--fontsize" | "--font-size" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::FontSize(parse_u32_arg(flag, val)?));
        }
        "--font-size-strict" | "--fontsizestrict" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::FontSizeStrict(v));
        }
        "--font-size-norm" | "--fontsizenorm" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::FontSizeNorm(v));
        }
        "-N" | "--fontname" | "--font-name" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::FontName(val.to_owned()));
        }
        "-O" | "--opacity" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::Opacity(parse_u8_arg(flag, val)?));
        }
        "-L" | "--outline" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::Outline(parse_finite_f64(flag, val)?));
        }
        "--outline-blur" | "--outlineblur" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::OutlineBlur(parse_finite_f64(flag, val)?));
        }
        "--outline-opacity" | "--outlineopacity" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::OutlineOpacity(parse_u8_arg(flag, val)?));
        }
        "-D" | "--shadow" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::Shadow(parse_finite_f64(flag, val)?));
        }
        "-B" | "--bold" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::Bold(v));
        }
        "--saveblocked" | "--save-blocked" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::SaveBlocked(v));
        }
        "--showusernames" | "--show-usernames" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::ShowUsernames(v));
        }
        "--showmsgbox" | "--show-msgbox" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::ShowMsgBox(v));
        }
        "--msgboxsize" | "--msgbox-size" => {
            let sz = parse_u32_pair_arg(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::MsgBoxSize(sz));
        }
        "--msgboxpos" | "--msgbox-pos" => {
            let pos = parse_i32_pair_arg(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::MsgBoxPos(pos));
        }
        "--msgboxfontsize" | "--msgbox-fontsize" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::MsgBoxFontSize(parse_u32_arg(flag, val)?));
        }
        "--msgboxduration" | "--msgbox-duration" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let secs = parse_finite_f64(flag, val)?;
            let dur = optional_duration_from_secs(flag, secs).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::MsgBoxDuration(dur));
        }
        "--giftminprice" | "--gift-min-price" => {
            let val = take_value(flag, inline, tokens, idx)?;
            out.ops
                .push(ConfigOp::GiftMinPrice(parse_finite_f64(flag, val)?));
        }
        "--giftmergetolerance" | "--gift-merge-tolerance" => {
            if inline.is_none()
                && *idx < tokens.len()
                && (!tokens[*idx].starts_with('-') || is_negative_number(&tokens[*idx]))
            {
                *idx += 1;
            }
            out.warnings.push(Warning::DeprecatedOption {
                option: flag.to_owned(),
                message: "gift combo merging is handled automatically",
            });
        }
        "-b" | "--blockmode" | "--block-mode" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let rules = BlockRules::from_str(val).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::BlockRules(rules));
        }
        "--statmode" | "--stat-mode" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let flags = StatFlags::from_str(val).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::StatMode(flags));
        }
        "--blacklist" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let trimmed = val.trim();
            let path = if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("null")
                || trimmed.eq_ignore_ascii_case("none")
            {
                None
            } else {
                Some(PathBuf::from(trimmed))
            };
            out.ops.push(ConfigOp::Blacklist(path));
        }
        "--blacklist-regex" | "--blacklistregex" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::BlacklistRegex(v));
        }
        "--force" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ops.push(ConfigOp::Overwrite(v));
        }
        "--ignore-warnings" | "--ignorewarnings" => {
            let v = take_optional_bool(flag, inline, tokens, idx)?;
            out.ignore_warnings = v;
            if v {
                out.ops.push(ConfigOp::Overwrite(true));
            }
        }
        "--width-mode" | "--widthmode" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let mode = WidthMode::from_str(val).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::WidthMode(mode));
        }
        "--strict" => {
            let strict = take_optional_bool(flag, inline, tokens, idx)?;
            let mode = if strict {
                ParseMode::Strict
            } else {
                ParseMode::Lenient
            };
            out.ops.push(ConfigOp::ParseMode(mode));
        }
        "--sc-price-unit" | "--scpriceunit" => {
            let val = take_value(flag, inline, tokens, idx)?;
            let unit = ScPriceUnit::from_str(val).map_err(map_err_to_cli)?;
            out.ops.push(ConfigOp::ScPriceUnit(unit));
        }
        f if f.starts_with("--check-version") => {}
        other => {
            return Err(CliError::InvalidArgs(format!(
                "unknown CLI option '{other}'"
            )));
        }
    }

    Ok(())
}

fn split_long_inline(token: &str) -> (&str, Option<&str>) {
    if token.starts_with("--")
        && let Some((flag, val)) = token.split_once('=')
    {
        return (flag, Some(val));
    }
    (token, None)
}

fn take_value<'a>(
    flag: &str,
    inline: Option<&'a str>,
    tokens: &'a [String],
    idx: &mut usize,
) -> CliResult<&'a str> {
    if let Some(val) = inline {
        return Ok(val);
    }
    let Some(val) = tokens.get(*idx) else {
        return Err(CliError::InvalidArgs(format!(
            "option '{flag}' requires a value"
        )));
    };
    *idx += 1;
    Ok(val.as_str())
}

fn take_optional_bool(
    flag: &str,
    inline: Option<&str>,
    tokens: &[String],
    idx: &mut usize,
) -> CliResult<bool> {
    if let Some(val) = inline {
        return parse_bool_literal(val).ok_or_else(|| {
            CliError::InvalidArgs(format!("invalid boolean value '{val}' for option '{flag}'"))
        });
    }
    if let Some(next) = tokens.get(*idx)
        && let Some(parsed) = parse_bool_literal(next)
    {
        *idx += 1;
        return Ok(parsed);
    }
    Ok(true)
}

fn parse_bool_literal(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_u32_pair_arg(
    flag: &str,
    inline: Option<&str>,
    tokens: &[String],
    idx: &mut usize,
) -> CliResult<Resolution> {
    let first = take_value(flag, inline, tokens, idx)?;
    if let Some(res) = parse_u32_pair_str(first) {
        return Ok(res);
    }
    if inline.is_some() {
        return Err(CliError::InvalidArgs(format!(
            "invalid '{flag}' value '{first}' (expected WxH)"
        )));
    }
    let width = parse_u32_arg(flag, first)?;
    let second = take_value(flag, None, tokens, idx)?;
    let height = parse_u32_arg(flag, second)?;
    Ok(Resolution { width, height })
}

fn parse_i32_pair_arg(
    flag: &str,
    inline: Option<&str>,
    tokens: &[String],
    idx: &mut usize,
) -> CliResult<Point> {
    let first = take_value(flag, inline, tokens, idx)?;
    if let Some(pt) = parse_i32_pair_str(first) {
        return Ok(pt);
    }
    if inline.is_some() {
        return Err(CliError::InvalidArgs(format!(
            "invalid '{flag}' value '{first}' (expected XxY)"
        )));
    }
    let x = parse_i32_arg(flag, first)?;
    let second = take_value(flag, None, tokens, idx)?;
    let y = parse_i32_arg(flag, second)?;
    Ok(Point { x, y })
}

fn parse_u32_arg(flag: &str, val: &str) -> CliResult<u32> {
    val.trim().parse::<u32>().map_err(|_| {
        CliError::InvalidArgs(format!(
            "invalid unsigned integer '{val}' for option '{flag}'"
        ))
    })
}

fn parse_u8_arg(flag: &str, val: &str) -> CliResult<u8> {
    val.trim().parse::<u8>().map_err(|_| {
        CliError::InvalidArgs(format!(
            "invalid byte value '{val}' (expected 0..=255) for option '{flag}'"
        ))
    })
}

fn parse_i32_arg(flag: &str, val: &str) -> CliResult<i32> {
    val.trim()
        .parse::<i32>()
        .map_err(|_| CliError::InvalidArgs(format!("invalid integer '{val}' for option '{flag}'")))
}

fn parse_finite_f64(flag: &str, val: &str) -> CliResult<f64> {
    try_parse_finite_f64(val)
        .ok_or_else(|| CliError::InvalidArgs(format!("invalid number '{val}' for option '{flag}'")))
}

fn try_parse_finite_f64(val: &str) -> Option<f64> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn is_negative_number(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('-') else {
        return false;
    };
    let bytes = rest.as_bytes();
    let starts_numeric = !bytes.is_empty()
        && (bytes[0].is_ascii_digit()
            || (bytes[0] == b'.' && bytes.len() > 1 && bytes[1].is_ascii_digit()));
    starts_numeric && s.parse::<f64>().is_ok_and(f64::is_finite)
}

fn map_err_to_cli(err: Error) -> CliError {
    match err {
        Error::InvalidConfig(msg) => CliError::InvalidArgs(msg),
        other => CliError::Danmaku(other),
    }
}

fn default_save_path(default_config_file: Option<&Path>) -> PathBuf {
    default_config_file
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("DanmakuFactoryConfig.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parses_help_and_version_including_gui_check_version_probe() {
        assert!(matches!(parse_args(["-h"], None).unwrap(), CliAction::Help));
        assert!(matches!(
            parse_args(["--help"], None).unwrap(),
            CliAction::Help
        ));
        assert!(matches!(
            parse_args(std::iter::empty::<&str>(), None).unwrap(),
            CliAction::Help
        ));
        assert!(matches!(
            parse_args(["-v"], None).unwrap(),
            CliAction::Version
        ));
        assert!(matches!(
            parse_args(["-V"], None).unwrap(),
            CliAction::Version
        ));
        assert!(matches!(
            parse_args(["--version"], None).unwrap(),
            CliAction::Version
        ));
        assert!(matches!(
            parse_args(["--check-version-1.70"], None).unwrap(),
            CliAction::Version
        ));
        assert!(matches!(
            parse_args(["--check-version-2.1.2"], None).unwrap(),
            CliAction::Version
        ));

        let CliAction::Convert(inv) = parse_args(
            [
                "--check-version-1.70",
                "-i",
                "a.xml",
                "-o",
                "b.ass",
                "--ignore-warnings",
            ],
            None,
        )
        .unwrap() else {
            panic!("expected Convert when --check-version-* is combined with -i/-o");
        };
        assert!(inv.write_options.overwrite);
        assert!(inv.ignore_warnings);

        let CliAction::Convert(no_force) = parse_args(
            [
                "--check-version-1.70",
                "-i",
                "a.xml",
                "-o",
                "b.ass",
                "--ignore-warnings",
                "--force",
                "false",
            ],
            None,
        )
        .unwrap() else {
            panic!("expected Convert");
        };
        assert!(!no_force.write_options.overwrite);
    }

    #[test]
    fn parses_multi_input_formats_output_format_and_per_file_timeshift() {
        let CliAction::Convert(inv) = parse_args(
            [
                "-i", "xml", "a.xml", "json", "b.json", "c.xml", "-o", "ass", "out.ass", "-t",
                "-2.5", "3.0", "-256",
            ],
            None,
        )
        .unwrap() else {
            panic!("expected Convert");
        };

        assert_eq!(inv.inputs.len(), 3);
        assert_eq!(inv.inputs[0].path, PathBuf::from("a.xml"));
        assert_eq!(inv.inputs[0].format, Some(InputFormat::Xml));
        assert_eq!(inv.inputs[0].time_offset, TimeOffset::from_millis(-2_500));

        assert_eq!(inv.inputs[1].path, PathBuf::from("b.json"));
        assert_eq!(inv.inputs[1].format, Some(InputFormat::Json));
        assert_eq!(inv.inputs[1].time_offset, TimeOffset::from_millis(3_000));

        assert_eq!(inv.inputs[2].path, PathBuf::from("c.xml"));
        assert_eq!(inv.inputs[2].format, None);
        assert_eq!(inv.inputs[2].time_offset, TimeOffset::from_millis(-256_000));

        assert_eq!(inv.output_path, PathBuf::from("out.ass"));
        assert_eq!(inv.write_options.format, Some(OutputFormat::Ass));
        assert!(!inv.write_options.overwrite);

        let CliAction::Convert(broadcast) = parse_args(
            ["-i", "a.xml", "b.xml", "-o", "out.ass", "-t", "-1.25"],
            None,
        )
        .unwrap() else {
            panic!("expected Convert");
        };
        assert_eq!(
            broadcast.inputs[0].time_offset,
            TimeOffset::from_millis(-1_250)
        );
        assert_eq!(
            broadcast.inputs[1].time_offset,
            TimeOffset::from_millis(-1_250)
        );

        let err = parse_args(
            [
                "-i", "a.xml", "b.xml", "c.xml", "-o", "out.ass", "-t", "1", "2",
            ],
            None,
        )
        .unwrap_err();
        assert!(matches!(err, CliError::InvalidArgs(_)));
    }

    #[test]
    fn handles_negative_values_scroll_speed_and_pair_syntaxes() {
        let CliAction::Convert(inv) = parse_args(
            [
                "-i",
                "in.xml",
                "-o",
                "out.ass",
                "-r",
                "1280",
                "720",
                "--density",
                "-1",
                "--scroll-speed",
                "constant",
                "--line-spacing",
                "-256",
                "--top-margin",
                "-4",
                "--bottom-margin",
                "-8",
                "--msgboxsize",
                "420",
                "800",
                "--msgboxpos",
                "-10",
                "-256",
                "-B",
                "--font-size-strict",
                "--font-size-norm",
                "false",
                "--showmsgbox",
                "false",
                "--saveblocked",
                "false",
                "--showusernames",
                "--giftmergetolerance",
                "5",
                "-b",
                "R2L-colour-TOP",
                "--statmode",
                "TABLE,HISTOGRAM",
                "--width-mode",
                "legacy",
                "--strict",
                "--sc-price-unit",
                "milliyuan",
                "--force",
                "--ignore-warnings",
            ],
            None,
        )
        .unwrap() else {
            panic!("expected Convert");
        };

        let cfg = &inv.config;
        assert_eq!(
            cfg.canvas.resolution,
            Resolution {
                width: 1280,
                height: 720
            }
        );
        assert_eq!(cfg.scroll.density, DensityMode::NoOverlap);
        assert_eq!(cfg.scroll.speed_mode, ScrollSpeedMode::ConstantDuration);
        assert_eq!(cfg.scroll.line_spacing, -256);
        assert_eq!(cfg.canvas.top_margin, -4);
        assert_eq!(cfg.canvas.bottom_margin, -8);
        assert_eq!(
            cfg.msgbox.size,
            Resolution {
                width: 420,
                height: 800
            }
        );
        assert_eq!(cfg.msgbox.pos, Point { x: -10, y: -256 });
        assert!(cfg.typography.bold);
        assert!(cfg.typography.font_size_strict);
        assert!(!cfg.typography.font_size_norm);
        assert!(!cfg.msgbox.enabled);
        assert!(!cfg.output.save_blocked);
        assert!(cfg.scroll.show_usernames);
        assert_eq!(
            cfg.filter.block_rules,
            BlockRules::R2L | BlockRules::COLOR | BlockRules::TOP
        );
        assert_eq!(
            cfg.output.stat_mode,
            StatFlags::TABLE | StatFlags::HISTOGRAM
        );
        assert_eq!(cfg.scroll.width_mode, WidthMode::LegacyCompat);
        assert_eq!(cfg.parse.mode, ParseMode::Strict);
        assert_eq!(cfg.parse.sc_price_unit, ScPriceUnit::MilliYuan);
        assert!(inv.write_options.overwrite);
        assert!(inv.ignore_warnings);
        assert_eq!(inv.warnings.len(), 1);
        assert!(inv.warnings[0].to_string().contains("giftmergetolerance"));

        let CliAction::Convert(single_pair) = parse_args(
            [
                "-i",
                "in.xml",
                "-o",
                "out.ass",
                "-r",
                "2560x1440",
                "--msgboxsize",
                "400*900",
                "--msgboxpos",
                "-20,-40",
                "-B",
                "false",
                "--scrollspeed=smooth",
            ],
            None,
        )
        .unwrap() else {
            panic!("expected Convert");
        };
        assert_eq!(
            single_pair.config.canvas.resolution,
            Resolution::new(2560, 1440)
        );
        assert_eq!(single_pair.config.msgbox.size, Resolution::new(400, 900));
        assert_eq!(single_pair.config.msgbox.pos, Point::new(-20, -40));
        assert!(!single_pair.config.typography.bold);
        assert_eq!(
            single_pair.config.scroll.speed_mode,
            ScrollSpeedMode::BilibiliSmooth
        );

        let dec_err = parse_args(
            ["-i", "in.xml", "-o", "out.ass", "-r", "1920.5", "1080"],
            None,
        )
        .unwrap_err();
        assert!(matches!(dec_err, CliError::InvalidArgs(_)));
    }

    #[test]
    fn config_precedence_is_default_then_exe_dir_then_dash_c_then_cli_flags_regardless_of_order() {
        let dir = TempDir::new().unwrap();
        let exe_cfg = dir.path().join("DanmakuFactoryConfig.json");
        let cfg1 = dir.path().join("first.json");
        let cfg2 = dir.path().join("second.json");

        std::fs::write(
            &exe_cfg,
            r#"{"fontsize": 30, "opacity": 150, "fontname": "FromExe", "scrolltime": 8.0}"#,
        )
        .unwrap();
        std::fs::write(&cfg1, r#"{"fontsize": 40, "opacity": 170}"#).unwrap();
        std::fs::write(&cfg2, r#"{"fontsize": 50, "scrolltime": 10.0}"#).unwrap();

        let CliAction::Convert(inv) = parse_args(
            [
                "--fontsize",
                "60",
                "-i",
                "in.xml",
                "-o",
                "out.ass",
                "-c",
                cfg1.to_str().unwrap(),
                cfg2.to_str().unwrap(),
            ],
            Some(&exe_cfg),
        )
        .unwrap() else {
            panic!("expected Convert");
        };

        assert_eq!(inv.config.typography.font_size, 60);
        assert_eq!(inv.config.scroll.scroll_time, Duration::from_secs(10));
        assert_eq!(inv.config.typography.opacity, 170);
        assert_eq!(inv.config.typography.font_name, "FromExe");

        let mut existing = inv.config.clone();
        let mut bl_path = None;
        let warnings = apply_flags(
            &mut existing,
            &mut bl_path,
            [
                "-S",
                "46",
                "--blacklist",
                "rules.txt",
                "--giftmergetolerance",
                "10",
                "-c",
                cfg1.to_str().unwrap(),
            ],
        )
        .unwrap();
        assert_eq!(existing.typography.font_size, 46);
        assert_eq!(existing.typography.font_name, "FromExe");
        assert_eq!(bl_path, Some(PathBuf::from("rules.txt")));
        assert_eq!(warnings.len(), 1);
    }
}
