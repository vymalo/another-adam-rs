//! The `config` command of `adam-coder` and `adam-agent` (ADR 0099, slice C3).
//!
//! ```text
//! <binary> config print [--sources]        the effective configuration, secrets redacted
//! <binary> config print --emit-file [PATH] a file that adopts the environment, secrets as ${VAR}
//! <binary> config check                    load and validate; exit 0, or 78 with every problem
//! ```
//!
//! `--config <path>` is taken off the command line first ([`take_config_flag`](crate::settings::take_config_flag)),
//! so it works before and after the subcommand. Nothing here starts a server, a logger or a
//! connection: the command reads the file, the environment and the parsers' own checks, and
//! answers on standard output and standard error.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;

use adam_config::{Key, Loader, Lookup, Settings};

use crate::{ConfigError, EX_CONFIG};

/// The word that selects the command.
pub const SUBCOMMAND: &str = "config";
/// Exit code for a wrong command line (`EX_USAGE`).
pub const EX_USAGE: u8 = 64;

/// A binary's identity for the command.
#[derive(Debug, Clone, Copy)]
pub struct Tool<'a> {
    /// The binary's name, for messages.
    pub name: &'a str,
    /// Its table of keys.
    pub table: &'a [Key],
    /// The URL of its JSON Schema (the first line of an emitted file).
    pub schema_url: &'a str,
}

/// What was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Command {
    /// `config print`: the effective configuration; `sources` adds each value's layer.
    Print {
        /// Name the layer of each value.
        sources: bool,
    },
    /// `config print --emit-file`: a file for the current environment, to standard output or `out`.
    EmitFile {
        /// Where to write it (a file that must not exist yet); standard output when `None`.
        out: Option<PathBuf>,
    },
    /// `config check`.
    Check,
    /// `config --help`.
    Help,
}

/// `Some` when `args` (the arguments after the program name, `--config` already taken) start with
/// the `config` command: the command, or the usage problem. `None` for anything else.
pub fn parse(args: &[OsString]) -> Option<Result<Command, String>> {
    let (first, rest) = args.split_first()?;
    if first != SUBCOMMAND {
        return None;
    }
    let rest: Vec<&str> = match rest.iter().map(|a| a.to_str()).collect::<Option<_>>() {
        Some(v) => v,
        None => return Some(Err("arguments must be valid UTF-8".to_owned())),
    };
    Some(parse_rest(&rest))
}

fn parse_rest(rest: &[&str]) -> Result<Command, String> {
    match rest {
        [] | ["--help" | "-h" | "help"] => Ok(Command::Help),
        ["check"] => Ok(Command::Check),
        ["check", other, ..] => Err(format!("config check takes no argument, got `{other}`")),
        ["print", flags @ ..] => {
            let mut sources = false;
            let mut emit = false;
            let mut out = None;
            let mut i = 0;
            while i < flags.len() {
                match flags[i] {
                    "--sources" => sources = true,
                    "--emit-file" => {
                        emit = true;
                        if let Some(next) = flags.get(i + 1).filter(|n| !n.starts_with('-')) {
                            out = Some(PathBuf::from(next));
                            i += 1;
                        }
                    }
                    f if f.starts_with("--emit-file=") => {
                        emit = true;
                        out = Some(PathBuf::from(&f["--emit-file=".len()..]));
                    }
                    other => return Err(format!("config print: unknown argument `{other}`")),
                }
                i += 1;
            }
            match (emit, sources) {
                (true, true) => Err("--sources and --emit-file cannot be used together".to_owned()),
                (true, false) => Ok(Command::EmitFile { out }),
                (false, sources) => Ok(Command::Print { sources }),
            }
        }
        [other, ..] => Err(format!("config: unknown command `{other}` (print, check)")),
    }
}

/// What `config --help` prints.
pub fn usage(name: &str) -> String {
    format!(
        "{name} config <command>\n\
         \n\
         Commands:\n\
         \x20 print [--sources]          The configuration in force, every secret as <redacted>;\n\
         \x20                            --sources adds the layer of each value (default, file, env).\n\
         \x20 print --emit-file [PATH]   A configuration file that adopts the current environment:\n\
         \x20                            secrets as ${{VAR}} references, never values. To PATH (which\n\
         \x20                            must not exist) or to standard output.\n\
         \x20 check                      Load and validate the configuration, listing every problem.\n\
         \x20                            Exit 0 when it is valid, 78 when it is not.\n\
         \n\
         Options:\n\
         \x20     --config <path>        The configuration file (before or after the command).\n"
    )
}

/// Run `command`: answer on `out` and `err`, and return the exit code (0, 64 for a wrong command
/// line, 78 for a configuration that is not valid, 71 when the output cannot be written).
///
/// `validate` is the binary's own parse of the settings, so `check` holds what a start would hold
/// (ranges, required values, files that must exist), not only the file's keys and kinds.
pub fn run(
    tool: &Tool<'_>,
    command: &Command,
    flag: Option<&str>,
    env: &dyn Lookup,
    validate: &dyn Fn(&Settings) -> Result<(), ConfigError>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let name = tool.name;
    let outcome = match command {
        Command::Help => write!(out, "{}", usage(name)),
        Command::EmitFile { out: path } => {
            let text = adam_config::emit_file(tool.table, env, tool.schema_url);
            return match path {
                None => finish(write!(out, "{text}"), err, name),
                Some(path) => finish(write_new(path, &text), err, name),
            };
        }
        Command::Print { .. } | Command::Check => {
            let settings = match Loader::new(tool.table, env).config_flag(flag).load() {
                Ok(s) => s,
                Err(e) => return refuse(err, name, &ConfigError::from(e)),
            };
            let in_force = match settings.file() {
                Some(p) => format!("file {}", p.display()),
                None => "no file, the environment and the defaults".to_owned(),
            };
            match command {
                Command::Print { sources } => {
                    // A print shows what is in force even when a parser would refuse it; the
                    // refusal is `check`'s to report.
                    write!(
                        out,
                        "# {name}: {in_force}\n{}",
                        adam_config::effective(tool.table, &settings, *sources)
                    )
                }
                _ => match validate(&settings) {
                    Err(e) => return refuse(err, name, &e),
                    Ok(()) => writeln!(
                        out,
                        "{name}: configuration valid ({in_force}, {} keys from the file)",
                        settings.file_keys()
                    ),
                },
            }
        }
    };
    finish(outcome, err, name)
}

fn write_new(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())
}

fn finish(result: std::io::Result<()>, err: &mut dyn Write, name: &str) -> u8 {
    match result {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(err, "{name}: {e}");
            crate::EX_OSERR
        }
    }
}

fn refuse(err: &mut dyn Write, name: &str, e: &ConfigError) -> u8 {
    let _ = writeln!(err, "{name}: {e}");
    EX_CONFIG
}

/// A wrong command line: the problem and the usage on `err`, exit 64.
pub fn usage_error(err: &mut dyn Write, name: &str, problem: &str) -> u8 {
    let _ = writeln!(err, "{name}: {problem}\n\n{}", usage(name));
    EX_USAGE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Option<Result<Command, String>> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        parse(&args)
    }

    #[test]
    fn only_the_config_word_selects_the_command() {
        assert_eq!(p(&[]), None);
        assert_eq!(p(&["export", "--help"]), None);
        assert_eq!(p(&["--version"]), None);
    }

    #[test]
    fn the_commands_and_their_flags_parse() {
        assert_eq!(p(&["config"]), Some(Ok(Command::Help)));
        assert_eq!(p(&["config", "--help"]), Some(Ok(Command::Help)));
        assert_eq!(p(&["config", "check"]), Some(Ok(Command::Check)));
        assert_eq!(
            p(&["config", "print"]),
            Some(Ok(Command::Print { sources: false }))
        );
        assert_eq!(
            p(&["config", "print", "--sources"]),
            Some(Ok(Command::Print { sources: true }))
        );
        assert_eq!(
            p(&["config", "print", "--emit-file"]),
            Some(Ok(Command::EmitFile { out: None }))
        );
        assert_eq!(
            p(&["config", "print", "--emit-file", "a.yaml"]),
            Some(Ok(Command::EmitFile {
                out: Some("a.yaml".into())
            }))
        );
        assert_eq!(
            p(&["config", "print", "--emit-file=b.yaml"]),
            Some(Ok(Command::EmitFile {
                out: Some("b.yaml".into())
            }))
        );
    }

    #[test]
    fn a_wrong_command_line_is_a_problem() {
        for args in [
            &["config", "nope"][..],
            &["config", "check", "x"],
            &["config", "print", "--nope"],
            &["config", "print", "--sources", "--emit-file"],
        ] {
            assert!(matches!(p(args), Some(Err(_))), "{args:?}");
        }
    }
}
