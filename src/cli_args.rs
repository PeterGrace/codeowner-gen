use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about, long_about = None)]
pub struct CliArgs {
    /// Input codeowners.yaml file(s). If omitted, known CODEOWNERS locations
    /// (.github/, repository root, docs/) are discovered automatically.
    pub input_files: Vec<PathBuf>,

    /// Path where the CODEOWNERS file should be written (only valid when
    /// processing a single input file). Defaults to a sibling CODEOWNERS file.
    #[arg(short = 'o', long = "output-file")]
    pub output_file: Option<PathBuf>,

    /// Update all existing default CODEOWNERS locations (.github/, root, docs/).
    /// When false and no explicit config files are specified, only the
    /// highest-precedence known location is updated.
    #[arg(
        long = "update-all",
        default_value_t = true,
        default_missing_value = "true",
        num_args = 0..=1,
        require_equals = true,
        action = clap::ArgAction::Set
    )]
    pub update_all: bool,

    /// Additional non-default codeowners.yaml file(s) to update alongside
    /// discovered default locations (when --update-all is true) or on their own.
    #[arg(long = "config-file", value_name = "FILE")]
    pub config_files: Vec<PathBuf>,

    /// Print the path of each generated CODEOWNERS file to stdout.
    #[arg(long = "print-outputs")]
    pub print_outputs: bool,
}
