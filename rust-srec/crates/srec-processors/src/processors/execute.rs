//! Execute processor for shell commands and programs with literal arguments.

use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::debug;

use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
};
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, FileKind, Needs, ProcessorContract, Produces, SkipReason, SkippedInput,
};
use srec_core::utils::filename::sanitize_filename;

#[cfg(test)]
mod media_compatibility_tests;
mod template;
use template::{PreparedShellCommand, ShellKind};

/// Configuration for execute command processor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecuteConfig {
    /// The command to execute. Supports variable substitution:
    /// - `{input}` - first input file path
    /// - `{input0}`, `{input1}`, ... - Nth input file path
    /// - `{inputs_json}` - JSON array of all inputs
    /// - `{output}` - first output file path
    /// - `{output0}`, `{output1}`, ... - Nth output file path
    /// - `{outputs_json}` - JSON array of all outputs
    ///
    /// Workflow step jobs carry no output paths, so the `output` placeholders
    /// expand to nothing there; name the file in the arguments and use
    /// `scan_output_dir` to hand it to the next step.
    /// - `{manifest_json}` - JSON of the session pairing (video/danmu per
    ///   segment) for paired-segment and session-complete pipelines, else `null`
    /// - `{streamer_id}` - streamer ID
    /// - `{session_id}` - session ID
    ///
    /// Placeholders path templates:
    /// - `{streamer}` - sanitized streamer name (falls back to streamer_id)
    /// - `{title}` - sanitized session title (falls back to empty)
    /// - `{platform}` - platform name (falls back to empty)
    /// - time placeholders like `%Y`, `%m`, `%d`, `%H`, `%M`, `%S`, `%t`, and `%%`
    ///
    /// The template compiler accepts placeholders in ordinary argument words
    /// and file redirects, transported through process-local bindings. Shell
    /// expansions and compound syntax with placeholders fail before spawning.
    /// See the documented platform-specific grammar and validation limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,

    /// Executable name or path, used instead of `command`. Not templated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,

    /// Literal arguments for `program`. Each entry supports the same placeholders
    /// as `command`, without shell quoting or splitting into additional arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,

    /// Directory to scan for new files after command execution.
    /// If specified, the processor will detect files created during execution
    /// and include them in the outputs for pipeline chaining. Supports the
    /// same placeholders as `command`. Only files absent before the command
    /// started and modified after it started count as new.
    #[serde(default)]
    pub scan_output_dir: Option<String>,

    /// File extension filter for scanning (e.g., "mp4", "mkv").
    /// Only files with this extension will be included in outputs.
    /// If not specified, all new files are included.
    #[serde(default)]
    pub scan_extension: Option<String>,

    /// The kinds of file the command runs on; every kind when missing or
    /// empty. The placeholders stand for files of these kinds only. The others
    /// go to the next step as they are, and the command does not run when
    /// nothing else arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_kinds: Option<Vec<FileKind>>,
}

impl ExecuteConfig {
    fn shell(command: String) -> Self {
        Self {
            command: Some(command),
            program: None,
            args: None,
            scan_output_dir: None,
            scan_extension: None,
            input_kinds: None,
        }
    }

    /// The kinds the command runs on; empty means any.
    fn accepted_kinds(&self) -> &[FileKind] {
        self.input_kinds.as_deref().unwrap_or_default()
    }

    fn validate(&self) -> Result<()> {
        match (&self.command, &self.program, &self.args) {
            (Some(_), None, None) => Ok(()),
            (None, Some(program), _) if !program.trim().is_empty() => {
                // Rust launches Windows batch files through cmd implicitly.
                #[cfg(windows)]
                if Path::new(program).extension().is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("bat") || extension.eq_ignore_ascii_case("cmd")
                }) {
                    return Err(srec_core::CoreError::config(
                        "Execute program mode requires an executable; use command for .bat or .cmd files",
                    ));
                }
                Ok(())
            }
            _ => Err(srec_core::CoreError::config(
                "Execute requires either command or a nonempty program with optional args; args cannot be used with command",
            )),
        }
    }
}

/// Match the compiler policy to the interpreter used by build_command.
const SHELL: ShellKind = if cfg!(windows) {
    ShellKind::Cmd
} else {
    ShellKind::Posix
};

fn substitute_argument<'a>(template: &str, resolve: impl Fn(&str) -> Option<&'a str>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut copied = 0;
    // Scan only the template so values containing placeholders stay literal.
    for (start, _) in template.match_indices('{') {
        if start < copied {
            continue;
        }
        if let Some(end) = template[start..].find('}') {
            let end = start + end;
            if let Some(value) = resolve(&template[start + 1..end]) {
                out.push_str(&template[copied..start]);
                out.push_str(value);
                copied = end + 1;
            }
        }
    }
    out.push_str(&template[copied..]);
    out
}

/// Processor for executing shell commands or programs with literal arguments.
pub struct ExecuteCommandProcessor {
    /// Command timeout in seconds, unless the workflow step sets its own.
    timeout_secs: u64,
}

impl ExecuteCommandProcessor {
    /// Create a new execute command processor.
    pub fn new() -> Self {
        Self {
            timeout_secs: 3600, // 1 hour default
        }
    }

    /// Set the command timeout.
    pub fn with_timeout(mut self, timeout_secs: u64) -> Self {
        self.timeout_secs = timeout_secs;
        self
    }

    /// Substitute variables in a command string for the shell that will run it.
    fn substitute_variables(command: &str, input: &ProcessorInput) -> Result<PreparedShellCommand> {
        Self::substitute_variables_for(SHELL, command, input)
    }

    /// Expand the template's own time tokens, then compile shell structure
    /// separately from the values carried in process-local bindings.
    ///
    /// Values carry platform-supplied text (a recording path built from the
    /// stream title, `{title}`, `{streamer}`), so they are treated as data
    /// rather than as command syntax: the `%Y`-style placeholders belong to the
    /// template and are expanded first, which leaves a `%` arriving with a
    /// value literal.
    fn substitute_variables_for(
        shell: ShellKind,
        command: &str,
        input: &ProcessorInput,
    ) -> Result<PreparedShellCommand> {
        let mut environment = Vec::new();
        let (command, protected_cmd) =
            Self::expand_variables_inner(Some(shell), command, input, &mut environment)?;
        Ok(PreparedShellCommand {
            command,
            environment,
            protected_cmd,
        })
    }

    fn expand_variables(
        shell: Option<ShellKind>,
        command: &str,
        input: &ProcessorInput,
    ) -> Result<String> {
        Self::expand_variables_inner(shell, command, input, &mut Vec::new()).map(|(text, _)| text)
    }

    fn expand_variables_inner(
        shell: Option<ShellKind>,
        command: &str,
        input: &ProcessorInput,
        environment: &mut Vec<(String, String)>,
    ) -> Result<(String, bool)> {
        let template = pipeline_common::expand_path_template(command);

        let input_path = input.inputs.first().map(|s| s.as_str()).unwrap_or("");
        let output_path = input.outputs.first().map(|s| s.as_str()).unwrap_or("");

        let inputs_json = serde_json::to_string(&input.inputs).unwrap_or_else(|_| "[]".to_string());
        let outputs_json =
            serde_json::to_string(&input.outputs).unwrap_or_else(|_| "[]".to_string());
        let manifest_json = input
            .manifest
            .as_deref()
            .and_then(|manifest| serde_json::to_string(manifest).ok())
            .unwrap_or_else(|| "null".to_string());

        // Same fallbacks as utils::filename::expand_placeholders: `{streamer}`
        // degrades to the id, `{title}` to empty, both filesystem-sanitized.
        let streamer_display = input
            .streamer_name
            .as_deref()
            .map(sanitize_filename)
            .unwrap_or_else(|| input.streamer_id.clone());
        let title_display = input
            .session_title
            .as_deref()
            .map(sanitize_filename)
            .unwrap_or_default();

        let resolve = |name: &str| match name {
            "input" => Some(input_path),
            "output" => Some(output_path),
            "inputs_json" => Some(inputs_json.as_str()),
            "outputs_json" => Some(outputs_json.as_str()),
            "manifest_json" => Some(manifest_json.as_str()),
            "streamer_id" => Some(input.streamer_id.as_str()),
            "session_id" => Some(input.session_id.as_str()),
            "streamer" => Some(streamer_display.as_str()),
            "title" => Some(title_display.as_str()),
            "platform" => Some(input.platform.as_deref().unwrap_or("")),
            // `{inputN}` / `{outputN}` past the end of the list stay literal.
            _ => name
                .strip_prefix("input")
                .and_then(|index| index.parse::<usize>().ok())
                .and_then(|index| input.inputs.get(index))
                .or_else(|| {
                    name.strip_prefix("output")
                        .and_then(|index| index.parse::<usize>().ok())
                        .and_then(|index| input.outputs.get(index))
                })
                .map(String::as_str),
        };
        match shell {
            Some(shell) => {
                let prefix = format!("_SREC_EXEC_{}", uuid::Uuid::new_v4().simple());
                let compiled = template::compile(&template, shell, resolve, &prefix)
                    .map_err(|error| srec_core::CoreError::config(error.to_string()))?;
                environment.extend(compiled.environment);
                Ok((compiled.command, compiled.protected_cmd))
            }
            None => Ok((substitute_argument(&template, resolve), false)),
        }
    }

    fn parse_config(input: &ProcessorInput) -> Result<ExecuteConfig> {
        let Some(config_str) = input.config.as_ref() else {
            return Err(srec_core::CoreError::Validation(
                "No config specified for execute processor".to_string(),
            ));
        };

        let trimmed = config_str.trim_start();
        let looks_like_json = matches!(
            trimmed.as_bytes().first(),
            Some(b'{') | Some(b'[') | Some(b'"')
        );

        if !looks_like_json {
            return Ok(ExecuteConfig::shell(config_str.clone()));
        }

        let value: serde_json::Value = serde_json::from_str(config_str).map_err(|e| {
            srec_core::CoreError::Validation(format!(
                "Invalid JSON for execute processor config: {e}. If you intended a raw command, \
                 pass it as a plain string (not starting with '{{', '[', or '\"') or as \
                 {{\"command\":\"...\"}}."
            ))
        })?;

        let config: ExecuteConfig = match value {
            serde_json::Value::Object(_) => serde_json::from_value(value).map_err(|e| {
                srec_core::CoreError::Validation(format!(
                    "Invalid execute processor config object (expected command or program with args): {e}"
                ))
            }),
            serde_json::Value::String(command) => Ok(ExecuteConfig::shell(command)),
            _ => Err(srec_core::CoreError::Validation(
                "Execute processor config must be a JSON object or JSON string".to_string(),
            )),
        }?;
        config.validate()?;
        Ok(config)
    }

    fn build_command(
        config: &ExecuteConfig,
        input: &ProcessorInput,
    ) -> Result<(Command, serde_json::Value)> {
        if let Some(program) = &config.program {
            let args = config
                .args
                .iter()
                .flatten()
                .map(|arg| Self::expand_variables(None, arg, input))
                .collect::<Result<Vec<_>>>()?;
            let mut cmd = Command::new(program);
            cmd.args(&args);
            return Ok((cmd, serde_json::json!({ "program": program, "args": args })));
        }

        let command = config
            .command
            .as_deref()
            .ok_or_else(|| srec_core::CoreError::config("Execute requires command or program"))?;
        let prepared = Self::substitute_variables(command, input)?;
        let command = &prepared.command;

        #[cfg(windows)]
        let cmd = {
            use std::os::windows::process::CommandExt;

            let mut cmd = Command::new("cmd");
            if prepared.protected_cmd {
                cmd.args(["/D", "/V:ON"]);
                cmd.env("PATHEXT", ".COM;.EXE");
            }
            cmd.args(["/S", "/C"]);
            cmd.envs(
                prepared
                    .environment
                    .iter()
                    .map(|(name, value)| (name, value)),
            );
            // Strip only the outer cmd /S pair. Private delayed bindings add
            // the canonical argv encoding after command syntax is parsed.
            cmd.as_std_mut().raw_arg(format!("\"{command}\""));
            cmd
        };

        #[cfg(not(windows))]
        let cmd = {
            debug_assert!(!prepared.protected_cmd);
            let mut cmd = Command::new("sh");
            cmd.args(["-c", command]);
            cmd.envs(
                prepared
                    .environment
                    .iter()
                    .map(|(name, value)| (name, value)),
            );
            cmd
        };
        Ok((cmd, serde_json::json!({ "command": command })))
    }

    /// Coarse filesystem timestamps (FAT: 2 s) may predate the moment the
    /// command started even for files it wrote.
    const MODIFIED_TOLERANCE: std::time::Duration = std::time::Duration::from_secs(2);

    /// Scan a directory and return all file paths. A directory that cannot be
    /// read is an error: treating it as empty would silently turn every file
    /// the command wrote into "no new files" and pass the inputs through.
    async fn scan_directory(dir: &Path, extension_filter: Option<&str>) -> Result<Vec<String>> {
        let mut files = Vec::new();
        let mut entries = tokio::fs::read_dir(dir)
            .await
            .map_err(|e| srec_core::CoreError::io_path("read output directory", dir, e))?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| srec_core::CoreError::io_path("read output directory", dir, e))?
        {
            let path = entry.path();
            let is_file = entry
                .file_type()
                .await
                .map_err(|e| {
                    srec_core::CoreError::io_path("inspect output directory entry", &path, e)
                })?
                .is_file();
            if !is_file {
                continue;
            }
            if let Some(ext_filter) = extension_filter {
                if let Some(ext) = path.extension().and_then(|e| e.to_str())
                    && ext.eq_ignore_ascii_case(ext_filter)
                {
                    files.push(path.to_string_lossy().to_string());
                }
            } else {
                files.push(path.to_string_lossy().to_string());
            }
        }

        Ok(files)
    }

    /// Detect new files created in a directory by comparing before/after snapshots.
    /// Files under `dir` that were absent from `before` and were modified at or
    /// after `started_at`. Several jobs of one preset can share a directory, so
    /// a file another job left there before this command ran is not this
    /// command's output even when the snapshot missed it.
    async fn detect_new_files(
        before: &HashSet<String>,
        dir: &Path,
        extension_filter: Option<&str>,
        started_at: std::time::SystemTime,
    ) -> Result<Vec<String>> {
        let after: HashSet<String> = Self::scan_directory(dir, extension_filter)
            .await?
            .into_iter()
            .collect();
        let threshold = started_at
            .checked_sub(Self::MODIFIED_TOLERANCE)
            .unwrap_or(started_at);

        let mut new_files = Vec::new();
        for path in after.difference(before) {
            let modified_after_start = match tokio::fs::metadata(path).await {
                Ok(metadata) => metadata
                    .modified()
                    .map(|modified| modified >= threshold)
                    .unwrap_or(true),
                // Vanished between the two scans: not an output of this command.
                Err(_) => false,
            };
            if modified_after_start {
                new_files.push(path.clone());
            } else {
                debug!(
                    path,
                    "Ignoring file that predates the command in the scanned output directory"
                );
            }
        }
        new_files.sort();
        Ok(new_files)
    }

    /// Total size of the listed files that exist, or `None` when none does.
    async fn total_size(paths: &[String]) -> Option<u64> {
        let sizes = super::inputs::input_size_map(paths).await;
        (!sizes.is_empty()).then(|| sizes.values().sum())
    }
}

impl Default for ExecuteCommandProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for ExecuteCommandProcessor {
    fn contract(&self) -> ProcessorContract {
        // A user command may read and write anything.
        ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Unknown,
            passes_on_skipped: false,
            tools: &[],
            checked: false,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        // Without a folder to look in, the step hands on what it received,
        // whatever files the command wrote.
        let scanned = config["scan_output_dir"].as_str();
        let mut flow = FileFlow::of(&self.contract());
        if super::utils::is_blank(scanned) {
            flow.produces = Produces::Passthrough;
        }
        flow.passes_on_skipped = !self.accepted_kinds(config).is_empty();
        flow
    }

    fn accepted_kinds(&self, config: &serde_json::Value) -> Vec<FileKind> {
        // A config that cannot be read fails the job, whatever it receives.
        ExecuteConfig::deserialize(config)
            .map(|config| config.accepted_kinds().to_vec())
            .unwrap_or_default()
    }

    /// A script after an upload or delete, such as a notification, does not
    /// need `{input}`. One for some kinds of file does.
    fn runs_without_inputs(&self, config: &serde_json::Value) -> bool {
        self.accepted_kinds(config).is_empty()
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        let input = ProcessorInput {
            config: (!config.is_null()).then(|| config.to_string()),
            ..Default::default()
        };
        Self::parse_config(&input)
            .err()
            .map(|error| ConfigProblem::Invalid(error.to_string()))
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Cpu
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["execute", "command"]
    }

    fn name(&self) -> &'static str {
        "ExecuteCommandProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        // Parse config - support JSON config, JSON string, and raw command string.
        // JSON object: {"command": "...", "scan_output_dir": "...", ...}
        // JSON string: "echo hello"
        // Raw string: echo hello
        let config = Self::parse_config(input)?;

        let received = &input.inputs;
        let kinds = config.accepted_kinds();
        let (accepted, others): (Vec<String>, Vec<String>) = received
            .iter()
            .cloned()
            .partition(|path| kinds.is_empty() || kinds.contains(&FileKind::of_path(path)));
        let skipped_inputs: Vec<SkippedInput> = others
            .iter()
            .map(|path| SkippedInput::new(path, SkipReason::WrongKind, true))
            .collect();
        if accepted.is_empty() && !kinds.is_empty() {
            ctx.info("No file of the chosen kinds; not running the command");
            return Ok(ProcessorOutput {
                outputs: others,
                metadata: Some(
                    serde_json::json!({ "status": "skipped", "reason": "no_matching_files" })
                        .to_string(),
                ),
                skipped_inputs,
                ..Default::default()
            });
        }
        let input = &ProcessorInput {
            inputs: accepted,
            ..input.clone()
        };

        let (mut cmd, mut metadata) = Self::build_command(&config, input)?;
        if let Some(command) = metadata.get("command").and_then(serde_json::Value::as_str) {
            ctx.info(format!("Executing command: {command}"));
        } else {
            ctx.info(format!(
                "Executing program: {}",
                cmd.as_std().get_program().to_string_lossy()
            ));
        }

        // The scan directory accepts the same placeholders as the command, so a
        // per-streamer or per-day output folder can be scanned.
        let scan_output_dir = match config.scan_output_dir.as_deref() {
            Some(dir) => Some(Self::expand_variables(None, dir, input)?),
            None => None,
        };

        // Take snapshot of output directory before execution (if scanning enabled)
        let before_snapshot: Option<HashSet<String>> = if let Some(ref dir) = scan_output_dir {
            let dir_path = Path::new(dir);
            let is_dir = tokio::fs::metadata(dir_path)
                .await
                .map(|m| m.is_dir())
                .unwrap_or(false);

            if !is_dir {
                // Create directory if it doesn't exist (or isn't a directory yet)
                if let Err(e) = srec_core::utils::fs::ensure_dir_all_with_op(
                    "creating output directory",
                    dir_path,
                )
                .await
                {
                    ctx.warn(format!("Failed to create output directory {}: {}", dir, e));
                }
            }

            Some(
                Self::scan_directory(dir_path, config.scan_extension.as_deref())
                    .await?
                    .into_iter()
                    .collect(),
            )
        } else {
            None
        };

        let started_at = std::time::SystemTime::now();

        // Execute command and capture logs (with timeout)
        let timeout = ctx
            .step_timeout
            .unwrap_or(std::time::Duration::from_secs(self.timeout_secs));
        let command_output_result = tokio::time::timeout(
            timeout,
            crate::processors::utils::run_command_with_logs(&mut cmd, Some(ctx.log_sink.clone())),
        )
        .await;

        let command_output = match command_output_result {
            Ok(Ok(output)) => output,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                let message = format!("Command timed out after {}s", timeout.as_secs());
                ctx.error(message.clone());
                // Dropping the command future terminates its contained process tree.
                return Err(srec_core::CoreError::Other(message));
            }
        };

        if !command_output.status.success() {
            // Find last error log
            let error_msg = command_output
                .last_error_message()
                .map(str::to_owned)
                .unwrap_or_else(|| "Command failed".to_string());

            ctx.error(format!(
                "Command failed with status: {}",
                command_output.status
            ));
            return Err(srec_core::CoreError::Other(format!(
                "Command failed with exit code: {} - {}",
                command_output.status.code().unwrap_or(-1),
                error_msg
            )));
        }

        let duration = command_output.duration;

        ctx.info(format!("Command completed in {:.2}s", duration));

        // Metrics describe every input the command received, not only the first.
        let input_size_bytes = Self::total_size(&input.inputs).await;

        // Determine outputs for pipeline chaining
        // Priority:
        // 1. Scan output directory for new files (if configured)
        // 2. Use explicit outputs (if provided)
        // 3. Pass through inputs (fallback for chaining)
        let mut items_produced = Vec::new();
        // What the command made, beside the files it was not to run on.
        let made = |mut files: Vec<String>| {
            files.extend(others.iter().cloned());
            files
        };
        let outputs = if let (Some(dir), Some(before)) = (&scan_output_dir, &before_snapshot) {
            let new_files = Self::detect_new_files(
                before,
                Path::new(dir),
                config.scan_extension.as_deref(),
                started_at,
            )
            .await?;

            if new_files.is_empty() {
                debug!(
                    "No new files detected in {}, falling back to explicit outputs or input passthrough",
                    dir
                );

                if !input.outputs.is_empty() {
                    items_produced = input.outputs.clone();
                    made(input.outputs.clone())
                } else {
                    received.clone()
                }
            } else {
                ctx.info(format!(
                    "Detected {} new files in output directory",
                    new_files.len()
                ));
                for file in &new_files {
                    debug!("  - {}", file);
                }
                items_produced = new_files.clone();
                made(new_files)
            }
        } else if !input.outputs.is_empty() {
            // Use explicit outputs if provided.
            items_produced = input.outputs.clone();
            made(input.outputs.clone())
        } else {
            // Pass through inputs for chaining.
            received.clone()
        };

        metadata["scan_output_dir"] = serde_json::json!(scan_output_dir);
        metadata["scan_extension"] = serde_json::json!(config.scan_extension);
        let output_size_bytes = Self::total_size(&items_produced).await;
        Ok(ProcessorOutput {
            outputs,
            duration_secs: duration,
            metadata: Some(metadata.to_string()),
            items_produced,
            input_size_bytes,
            output_size_bytes,
            // The command received all of these; none failed individually.
            succeeded_inputs: input.inputs.clone(),
            skipped_inputs,
            logs: command_output.logs,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ExecuteCommandProcessor::substitute_variables_for` for the templates
    /// that are expected to substitute cleanly.
    fn subst(shell: ShellKind, command: &str, input: &ProcessorInput) -> PreparedShellCommand {
        ExecuteCommandProcessor::substitute_variables_for(shell, command, input)
            .expect("template should substitute")
    }

    #[test]
    fn program_config_rejects_ambiguous_or_malformed_modes() {
        for config in [
            serde_json::json!({}),
            serde_json::json!({ "program": "" }),
            serde_json::json!({ "program": "  " }),
            serde_json::json!({ "command": "echo ok", "program": "echo" }),
            serde_json::json!({ "command": "echo ok", "args": [] }),
            serde_json::json!({ "args": ["orphan"] }),
            serde_json::json!({ "program": "echo", "args": "one two" }),
            serde_json::json!({ "program": "echo", "args": [1] }),
        ] {
            let input = ProcessorInput {
                config: Some(config.to_string()),
                ..Default::default()
            };
            assert!(
                ExecuteCommandProcessor::parse_config(&input).is_err(),
                "{config}"
            );
        }
    }

    #[test]
    fn program_is_not_templated_and_arguments_default_to_empty() {
        let input = ProcessorInput {
            config: Some(serde_json::json!({ "program": "tool-{input}-%Y" }).to_string()),
            ..Default::default()
        };
        let config = ExecuteCommandProcessor::parse_config(&input).unwrap();
        let (cmd, _) = ExecuteCommandProcessor::build_command(&config, &input).unwrap();
        assert_eq!(cmd.as_std().get_program(), "tool-{input}-%Y");
        assert_eq!(cmd.as_std().get_args().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn program_mode_rejects_implicit_batch_shell() {
        for program in ["script.bat", r"C:\scripts\script.CMD"] {
            let input = ProcessorInput {
                config: Some(serde_json::json!({ "program": program }).to_string()),
                ..Default::default()
            };
            assert!(ExecuteCommandProcessor::parse_config(&input).is_err());
        }
    }

    #[test]
    fn literal_placeholders_preserve_unknown_nested_and_inserted_text() {
        let input = ProcessorInput {
            inputs: vec!["{output} %Y %PATH% !PATH! $HOME".to_string()],
            outputs: vec!["do not substitute".to_string()],
            ..Default::default()
        };
        let actual = ExecuteCommandProcessor::expand_variables(
            None,
            r#"{"path":"{input}","other":"{unknown}:{input99}"} {title} %%Y"#,
            &input,
        )
        .unwrap();
        assert_eq!(
            actual,
            r#"{"path":"{output} %Y %PATH% !PATH! $HOME","other":"{unknown}:{input99}"}  %Y"#
        );
    }

    const ARGUMENT_HELPER: &str = "processors::execute::tests::execute_argument_helper";

    #[test]
    fn execute_argument_helper() {
        let mut args = std::env::args().skip_while(|arg| arg != "--").skip(1);
        let Some(path) = args.next() else {
            return;
        };
        let args: Vec<String> = args.collect();
        std::fs::write(path, serde_json::to_vec(&args).unwrap()).unwrap();
        match args.first().map(String::as_str) {
            Some("__wait__") => std::thread::sleep(std::time::Duration::from_secs(5)),
            Some("__fail__") => std::process::exit(7),
            _ => {}
        }
    }

    fn argument_helper_input(captured: &Path, arguments: &[&str]) -> ProcessorInput {
        let mut args = vec![
            "--exact".to_string(),
            ARGUMENT_HELPER.to_string(),
            "--nocapture".to_string(),
            "--".to_string(),
            captured.to_str().unwrap().to_string(),
        ];
        args.extend(arguments.iter().map(|arg| arg.to_string()));
        ProcessorInput {
            config: Some(
                serde_json::json!({
                    "program": std::env::current_exe().unwrap(),
                    "args": args,
                    "scan_output_dir": captured.parent().unwrap(),
                    "scan_extension": "json",
                })
                .to_string(),
            ),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn program_passes_literal_arguments_and_discovers_output() {
        let dir = tempfile::tempdir().unwrap();
        let captured = dir.path().join("arguments.json");
        let arguments = [
            "",
            "a b",
            "quotes\" ' \\",
            "line\nbreak",
            "--option=value",
            "{input}",
            "{input1}",
            "{inputs_json}",
            "prefix={input}",
            "{title}",
        ];
        let mut input = argument_helper_input(&captured, &arguments);
        input.inputs = vec![
            r#"a b$(id);`id`'q"&.mp4"#.to_string(),
            "{title} %Y %PATH% !PATH! $HOME".to_string(),
        ];
        let result = ExecuteCommandProcessor::new()
            .with_timeout(10)
            .process(&input, &ProcessorContext::noop("literal-arguments"))
            .await
            .unwrap();
        let actual: Vec<String> =
            serde_json::from_slice(&tokio::fs::read(&captured).await.unwrap()).unwrap();
        let mut expected: Vec<String> = arguments[..5].iter().map(|arg| arg.to_string()).collect();
        expected.extend([
            input.inputs[0].clone(),
            input.inputs[1].clone(),
            serde_json::to_string(&input.inputs).unwrap(),
            format!("prefix={}", input.inputs[0]),
            String::new(),
        ]);
        assert_eq!(actual, expected);
        assert_eq!(result.outputs, vec![captured.to_str().unwrap()]);
    }

    /// The command sees the files of the chosen kinds only, and the others go
    /// on to the next step beside what it made.
    #[tokio::test]
    async fn a_command_for_videos_leaves_other_files_to_the_next_step() {
        let dir = tempfile::tempdir().unwrap();
        let captured = dir.path().join("arguments.json");
        let run = async |inputs: &[&str], scan: bool| {
            let mut input = argument_helper_input(&captured, &["{input}", "{inputs_json}"]);
            let mut config: serde_json::Value =
                serde_json::from_str(input.config.as_deref().unwrap()).unwrap();
            config["input_kinds"] = serde_json::json!(["video"]);
            if !scan {
                config["scan_output_dir"] = serde_json::Value::Null;
            }
            input.config = Some(config.to_string());
            input.inputs = inputs.iter().map(|&path| path.to_owned()).collect();
            ExecuteCommandProcessor::new()
                .process(&input, &ProcessorContext::noop("kinds"))
                .await
                .unwrap()
        };
        let chat = SkippedInput::new("/rec/a.xml", SkipReason::WrongKind, true);

        for inputs in [&["/rec/a.xml"][..], &[]] {
            let output = run(inputs, true).await;
            assert!(!captured.exists());
            assert_eq!(output.outputs, inputs);
            assert_eq!(output.skipped_inputs.len(), inputs.len());
            assert!(output.succeeded_inputs.is_empty());
        }

        let output = run(&["/rec/a.xml", "/rec/a.flv"], true).await;
        let arguments: Vec<String> =
            serde_json::from_slice(&std::fs::read(&captured).unwrap()).unwrap();
        assert_eq!(arguments, ["/rec/a.flv", r#"["/rec/a.flv"]"#]);
        assert_eq!(output.outputs, [captured.to_str().unwrap(), "/rec/a.xml"]);
        assert_eq!(output.skipped_inputs, [chat]);
        assert_eq!(output.succeeded_inputs, ["/rec/a.flv"]);

        // Without a folder to look in, the files go on as they came.
        let output = run(&["/rec/a.xml", "/rec/a.flv"], false).await;
        assert_eq!(output.outputs, ["/rec/a.xml", "/rec/a.flv"]);
    }

    #[tokio::test]
    async fn program_failure_and_timeout_fail_the_job() {
        // The last case's step timeout must replace the processor's default.
        for (mode, timeout, step_timeout, expected_error) in [
            ("__fail__", 10, None, "exit code: 7"),
            ("__wait__", 1, None, "timed out"),
            ("__wait__", 3600, Some(1), "timed out"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let input = argument_helper_input(&dir.path().join("arguments.json"), &[mode]);
            let ctx = ProcessorContext::noop("program-failure")
                .with_step_timeout(step_timeout.map(std::time::Duration::from_secs));
            let error = ExecuteCommandProcessor::new()
                .with_timeout(timeout)
                .process(&input, &ctx)
                .await
                .unwrap_err();
            assert!(error.to_string().contains(expected_error), "{error}");
        }
    }

    /// Test scan_directory helper function.
    #[tokio::test]
    async fn test_scan_directory_helper() {
        use tempfile::TempDir;
        use tokio::fs;

        let temp_dir = TempDir::new().unwrap();
        let dir = temp_dir.path();

        // Create some test files
        fs::write(dir.join("video.mp4"), "test").await.unwrap();
        fs::write(dir.join("audio.mp3"), "test").await.unwrap();
        fs::write(dir.join("log.txt"), "test").await.unwrap();

        // Scan all files
        let all_files = ExecuteCommandProcessor::scan_directory(dir, None)
            .await
            .unwrap();
        assert_eq!(all_files.len(), 3);

        // Scan only .mp4 files
        let mp4_files = ExecuteCommandProcessor::scan_directory(dir, Some("mp4"))
            .await
            .unwrap();
        assert_eq!(mp4_files.len(), 1);
        assert!(mp4_files[0].contains("video.mp4"));

        // Scan only .txt files
        let txt_files = ExecuteCommandProcessor::scan_directory(dir, Some("txt"))
            .await
            .unwrap();
        assert_eq!(txt_files.len(), 1);
        assert!(txt_files[0].contains("log.txt"));

        // A directory that cannot be read is reported, not treated as empty.
        let error = ExecuteCommandProcessor::scan_directory(&dir.join("missing"), None)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("read output directory"),
            "{error}"
        );
    }

    /// The scanned directory expands placeholders, and a file that was already
    /// there before the command started (another job's output that the snapshot
    /// missed, or an older file) is not reported as this command's output.
    #[tokio::test]
    async fn scan_output_dir_expands_placeholders_and_ignores_files_that_predate_the_command() {
        use tempfile::TempDir;

        let temp_dir = TempDir::new().unwrap();
        let output_dir = temp_dir.path().join("streamer-7");
        std::fs::create_dir_all(&output_dir).unwrap();
        let stale = output_dir.join("stale.txt");
        std::fs::write(&stale, "old").unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let fresh = output_dir.join("fresh.txt");
        let template_dir = temp_dir.path().join("{streamer}-{session_id}");
        #[cfg(windows)]
        let command = format!("echo new> \"{}\"", fresh.display());
        #[cfg(not(windows))]
        let command = format!("echo new > '{}'", fresh.display());
        let input = ProcessorInput {
            inputs: vec!["/input.mp4".to_string()],
            config: Some(
                serde_json::json!({
                    "command": command,
                    "scan_output_dir": template_dir.to_string_lossy(),
                    "scan_extension": "txt",
                })
                .to_string(),
            ),
            streamer_id: "streamer".to_string(),
            session_id: "7".to_string(),
            ..Default::default()
        };
        // The stale file was not in the snapshot from this run's point of view
        // when it is renamed into place by a sibling job; simulate that by
        // scanning a directory the snapshot could not see it in.
        let processor = ExecuteCommandProcessor::new();
        let result = processor
            .process(&input, &ProcessorContext::noop("test"))
            .await
            .unwrap();
        assert_eq!(result.outputs, vec![fresh.to_string_lossy().into_owned()]);
        let metadata: serde_json::Value =
            serde_json::from_str(result.metadata.as_deref().unwrap()).unwrap();
        assert_eq!(
            metadata["scan_output_dir"],
            serde_json::json!(output_dir.to_string_lossy())
        );

        let before = HashSet::new();
        let detected = ExecuteCommandProcessor::detect_new_files(
            &before,
            &output_dir,
            Some("txt"),
            std::time::SystemTime::now() - std::time::Duration::from_secs(60),
        )
        .await
        .unwrap();
        assert_eq!(detected, vec![fresh.to_string_lossy().into_owned()]);
        assert_eq!(result.succeeded_inputs, input.inputs);
        assert_eq!(
            result.output_size_bytes,
            Some(std::fs::metadata(&fresh).unwrap().len())
        );
    }

    /// Test scan output directory fallback prefers explicit outputs over input passthrough.
    #[tokio::test]
    async fn test_scan_output_directory_fallback_prefers_explicit_outputs() {
        use tempfile::TempDir;
        use tokio::fs;

        let temp_dir = TempDir::new().unwrap();
        let output_dir = temp_dir.path().join("output");
        fs::create_dir_all(&output_dir).await.unwrap();

        let processor = ExecuteCommandProcessor::new();
        let ctx = ProcessorContext::noop("test");

        let config = serde_json::json!({
            "command": "echo scanning test",
            "scan_output_dir": output_dir.to_string_lossy(),
        });

        let input = ProcessorInput {
            inputs: vec!["/input.mp4".to_string()],
            outputs: vec!["/explicit.mp4".to_string()],
            config: Some(config.to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let result = processor.process(&input, &ctx).await.unwrap();
        assert_eq!(result.outputs, vec!["/explicit.mp4".to_string()]);
    }

    /// Test raw command string (for dynamic job creation).
    #[tokio::test]
    async fn test_raw_command_string() {
        let processor = ExecuteCommandProcessor::new();
        let ctx = ProcessorContext::noop("test");

        // Raw command string (not JSON) - for dynamic job creation
        let input = ProcessorInput {
            inputs: vec!["/input.mp4".to_string()],
            outputs: vec![],
            config: Some("echo hello world".to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let result = processor.process(&input, &ctx).await.unwrap();

        // Should work and pass through inputs
        assert_eq!(result.outputs, vec!["/input.mp4".to_string()]);
    }

    /// Test JSON string config (for programmatic callers that always send JSON).
    #[tokio::test]
    async fn test_json_string_config() {
        let processor = ExecuteCommandProcessor::new();
        let ctx = ProcessorContext::noop("test");

        let input = ProcessorInput {
            inputs: vec!["/input.mp4".to_string()],
            outputs: vec![],
            config: Some("\"echo hello world\"".to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let result = processor.process(&input, &ctx).await.unwrap();
        assert_eq!(result.outputs, vec!["/input.mp4".to_string()]);
    }

    #[test]
    fn test_substitute_variables_multiple_inputs() {
        let input = ProcessorInput {
            inputs: vec!["/in0.mp4".to_string(), "/in1.json".to_string()],
            outputs: vec!["/out0.mp4".to_string(), "/out1.json".to_string()],
            streamer_id: "s".to_string(),
            session_id: "sess".to_string(),
            ..Default::default()
        };

        let cmd = "echo {input} {input0} {input1} {output} {output1} {inputs_json} {outputs_json} {streamer_id} {session_id}";
        let out = subst(ShellKind::Posix, cmd, &input);

        assert_eq!(
            out.environment
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>(),
            [
                "/in0.mp4",
                "/in0.mp4",
                "/in1.json",
                "/out0.mp4",
                "/out1.json",
                "[\"/in0.mp4\",\"/in1.json\"]",
                "[\"/out0.mp4\",\"/out1.json\"]",
                "s",
                "sess"
            ]
        );
    }

    #[test]
    fn manifest_json_expands_to_the_session_pairing_or_null() {
        use srec_core::domain::processor::{ManifestScope, ManifestSegment, PipelineInputManifest};
        let values = |out: PreparedShellCommand| {
            out.environment
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>()
        };
        let mut input = ProcessorInput {
            inputs: vec!["/in0.mp4".to_string()],
            ..Default::default()
        };
        let out = subst(ShellKind::Posix, "echo {manifest_json}", &input);
        assert_eq!(values(out), ["null"]);

        let manifest = PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Segment { index: 2 },
            vec![ManifestSegment {
                segment_index: 2,
                video: vec!["/in0.mp4".to_string()],
                danmu: vec!["/in0.xml".to_string()],
                paired: Vec::new(),
            }],
        );
        input.manifest = Some(std::sync::Arc::new(manifest.clone()));
        let out = subst(ShellKind::Posix, "echo {manifest_json}", &input);
        assert_eq!(values(out), [serde_json::to_string(&manifest).unwrap()]);
    }

    #[test]
    fn test_substitute_variables_rclone_style_placeholders() {
        let input = ProcessorInput {
            inputs: vec!["/in0.mp4".to_string()],
            outputs: vec![],
            streamer_id: "streamer-123".to_string(),
            session_id: "session-456".to_string(),
            streamer_name: Some("Streamer<Name>".to_string()),
            session_title: Some("Title:With:Colons".to_string()),
            platform: Some("Twitch".to_string()),
            config: None,
            ..Default::default()
        };

        let cmd = "echo {platform} {streamer} {title} {streamer_id} {session_id}";
        let out = subst(ShellKind::Posix, cmd, &input);

        assert_eq!(
            out.environment
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>(),
            [
                "Twitch",
                "Streamer_Name_",
                "Title_With_Colons",
                "streamer-123",
                "session-456"
            ]
        );
    }

    /// A command that writes nothing new to `scan_output_dir` passes its
    /// inputs on, so the next step still has something to work on.
    #[tokio::test]
    async fn test_scan_output_directory_integration() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let output_dir = temp_dir.path().join("output");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();

        let processor = ExecuteCommandProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let config = serde_json::json!({
            "command": "echo scanning test",
            "scan_output_dir": output_dir.to_string_lossy(),
        });
        let input = ProcessorInput {
            inputs: vec!["/input.mp4".to_string()],
            outputs: vec![],
            config: Some(config.to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let result = processor.process(&input, &ctx).await.unwrap();
        assert_eq!(result.outputs, vec!["/input.mp4".to_string()]);
    }
}
