use crate::cli_args::CliArgs;
use anyhow::{Result, bail};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

/// Known GitHub CODEOWNERS configuration file locations in GitHub's
/// documented precedence order: `.github/`, repository root, then `docs/`.
pub(crate) const DEFAULT_CONFIG_LOCATIONS: [&str; 3] = [
    ".github/codeowners.yaml",
    "codeowners.yaml",
    "docs/codeowners.yaml",
];

/// A resolved `(input_config, output_codeowners)` generation pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GenerationJob {
    pub input: PathBuf,
    pub output: PathBuf,
}

/// Returns the matching `CODEOWNERS` output path in the same directory as `config_path`.
pub(crate) fn output_for_config(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("CODEOWNERS"),
        _ => PathBuf::from("CODEOWNERS"),
    }
}

/// Resolves CLI arguments and repository state (rooted at `base_dir`) into an
/// ordered, deduplicated list of `(input, output)` generation jobs.
pub(crate) fn resolve_jobs(base_dir: &Path, args: &CliArgs) -> Result<Vec<GenerationJob>> {
    let mut explicit_configs = Vec::new();
    explicit_configs.extend(args.input_files.iter().cloned());
    explicit_configs.extend(args.config_files.iter().cloned());
    let explicit_configs = dedup_paths(base_dir, explicit_configs);

    if let Some(output_file) = &args.output_file {
        if explicit_configs.len() > 1 {
            bail!("--output-file cannot be used when processing multiple config files");
        }
        let input = if let Some(single) = explicit_configs.into_iter().next() {
            single
        } else {
            discover_default_configs(base_dir)
                .into_iter()
                .next()
                .ok_or_else(missing_defaults_error)?
        };
        return Ok(vec![GenerationJob {
            input,
            output: output_file.clone(),
        }]);
    }

    // Positional input_files explicitly select the files to process without
    // implicitly touching default locations.
    let selected_configs = if !args.input_files.is_empty() {
        explicit_configs
    } else {
        let discovered = discover_default_configs(base_dir);
        if args.update_all {
            let mut combined = discovered;
            combined.extend(args.config_files.iter().cloned());
            let combined = dedup_paths(base_dir, combined);
            if combined.is_empty() {
                return Err(missing_defaults_error());
            }
            combined
        } else if !args.config_files.is_empty() {
            dedup_paths(base_dir, args.config_files.clone())
        } else {
            let primary = discovered
                .into_iter()
                .next()
                .ok_or_else(missing_defaults_error)?;
            vec![primary]
        }
    };

    let jobs: Vec<GenerationJob> = selected_configs
        .into_iter()
        .map(|input| {
            let output = output_for_config(&input);
            GenerationJob { input, output }
        })
        .collect();

    ensure_unique_outputs(base_dir, &jobs)?;
    Ok(jobs)
}

fn discover_default_configs(base_dir: &Path) -> Vec<PathBuf> {
    DEFAULT_CONFIG_LOCATIONS
        .iter()
        .map(PathBuf::from)
        .filter(|rel| base_dir.join(rel).is_file())
        .collect()
}

fn missing_defaults_error() -> anyhow::Error {
    anyhow::anyhow!(
        "No codeowners.yaml found in default locations ({})",
        DEFAULT_CONFIG_LOCATIONS.join(", ")
    )
}

fn dedup_paths(base_dir: &Path, paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if seen.insert(path_identity(base_dir, &path)) {
            out.push(path);
        }
    }
    out
}

fn ensure_unique_outputs(base_dir: &Path, jobs: &[GenerationJob]) -> Result<()> {
    let mut seen = HashSet::new();
    for job in jobs {
        let key = output_identity(base_dir, &job.output);
        if !seen.insert(key) {
            bail!(
                "Multiple input configs map to the same output file: {}",
                job.output.display()
            );
        }
    }
    Ok(())
}

fn path_identity(base_dir: &Path, path: &Path) -> PathBuf {
    let full = base_dir.join(path);
    std::fs::canonicalize(&full).unwrap_or_else(|_| normalize_lexical(&full))
}

fn output_identity(base_dir: &Path, output: &Path) -> PathBuf {
    let full = base_dir.join(output);
    if let (Some(parent), Some(name)) = (full.parent(), full.file_name()) {
        let parent_id = std::fs::canonicalize(parent).unwrap_or_else(|_| normalize_lexical(parent));
        parent_id.join(name)
    } else {
        normalize_lexical(&full)
    }
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempRepo {
        path: PathBuf,
    }

    impl TempRepo {
        fn new() -> Self {
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "codeowner_gen_discovery_test_{}_{}",
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn touch(&self, rel: &str) {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(full, "---\nentries: []\n").unwrap();
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn parse(args: &[&str]) -> CliArgs {
        let mut argv = vec!["codeowner-gen"];
        argv.extend_from_slice(args);
        CliArgs::try_parse_from(argv).unwrap()
    }

    #[test]
    fn test_output_for_config_places_codeowners_alongside_config() {
        assert_eq!(
            output_for_config(Path::new("codeowners.yaml")),
            PathBuf::from("CODEOWNERS")
        );
        assert_eq!(
            output_for_config(Path::new(".github/codeowners.yaml")),
            PathBuf::from(".github/CODEOWNERS")
        );
        assert_eq!(
            output_for_config(Path::new("docs/codeowners.yaml")),
            PathBuf::from("docs/CODEOWNERS")
        );
        assert_eq!(
            output_for_config(Path::new("packages/api/codeowners.yaml")),
            PathBuf::from("packages/api/CODEOWNERS")
        );
    }

    #[test]
    fn test_update_all_defaults_to_updating_all_known_locations() {
        let repo = TempRepo::new();
        repo.touch(".github/codeowners.yaml");
        repo.touch("codeowners.yaml");
        repo.touch("docs/codeowners.yaml");

        let args = parse(&[]);
        assert!(args.update_all);

        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![
                GenerationJob {
                    input: PathBuf::from(".github/codeowners.yaml"),
                    output: PathBuf::from(".github/CODEOWNERS"),
                },
                GenerationJob {
                    input: PathBuf::from("codeowners.yaml"),
                    output: PathBuf::from("CODEOWNERS"),
                },
                GenerationJob {
                    input: PathBuf::from("docs/codeowners.yaml"),
                    output: PathBuf::from("docs/CODEOWNERS"),
                },
            ]
        );
    }

    #[test]
    fn test_update_all_only_updates_existing_locations() {
        let repo = TempRepo::new();
        repo.touch(".github/codeowners.yaml");

        let jobs = resolve_jobs(&repo.path, &parse(&[])).unwrap();
        assert_eq!(
            jobs,
            vec![GenerationJob {
                input: PathBuf::from(".github/codeowners.yaml"),
                output: PathBuf::from(".github/CODEOWNERS"),
            }]
        );
    }

    #[test]
    fn test_update_all_false_picks_highest_precedence_in_github_hierarchy() {
        let repo = TempRepo::new();
        repo.touch("codeowners.yaml");
        repo.touch("docs/codeowners.yaml");

        let args = parse(&["--update-all=false"]);
        assert!(!args.update_all);
        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![GenerationJob {
                input: PathBuf::from("codeowners.yaml"),
                output: PathBuf::from("CODEOWNERS"),
            }]
        );

        // .github takes precedence over root and docs
        repo.touch(".github/codeowners.yaml");
        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![GenerationJob {
                input: PathBuf::from(".github/codeowners.yaml"),
                output: PathBuf::from(".github/CODEOWNERS"),
            }]
        );
    }

    #[test]
    fn test_config_files_combined_with_defaults_and_deduped() {
        let repo = TempRepo::new();
        repo.touch(".github/codeowners.yaml");
        repo.touch("packages/a/codeowners.yaml");

        let args = parse(&[
            "--config-file",
            "./.github/codeowners.yaml",
            "--config-file",
            "packages/a/codeowners.yaml",
        ]);
        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![
                GenerationJob {
                    input: PathBuf::from(".github/codeowners.yaml"),
                    output: PathBuf::from(".github/CODEOWNERS"),
                },
                GenerationJob {
                    input: PathBuf::from("packages/a/codeowners.yaml"),
                    output: PathBuf::from("packages/a/CODEOWNERS"),
                },
            ]
        );
    }

    #[test]
    fn test_config_files_with_update_all_false_skips_defaults() {
        let repo = TempRepo::new();
        repo.touch(".github/codeowners.yaml");
        repo.touch("packages/a/codeowners.yaml");

        let args = parse(&[
            "--update-all=false",
            "--config-file",
            "packages/a/codeowners.yaml",
        ]);
        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![GenerationJob {
                input: PathBuf::from("packages/a/codeowners.yaml"),
                output: PathBuf::from("packages/a/CODEOWNERS"),
            }]
        );
    }

    #[test]
    fn test_config_files_succeeds_when_no_defaults_exist() {
        let repo = TempRepo::new();
        repo.touch("packages/a/codeowners.yaml");

        let args = parse(&["--config-file", "packages/a/codeowners.yaml"]);
        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![GenerationJob {
                input: PathBuf::from("packages/a/codeowners.yaml"),
                output: PathBuf::from("packages/a/CODEOWNERS"),
            }]
        );
    }

    #[test]
    fn test_explicit_positional_input_and_output_ignores_defaults() {
        let repo = TempRepo::new();
        repo.touch("codeowners.yaml");
        repo.touch("e2e/01/input.yaml");

        let args = parse(&["e2e/01/input.yaml", "-o", "/tmp/out"]);
        let jobs = resolve_jobs(&repo.path, &args).unwrap();
        assert_eq!(
            jobs,
            vec![GenerationJob {
                input: PathBuf::from("e2e/01/input.yaml"),
                output: PathBuf::from("/tmp/out"),
            }]
        );
    }

    #[test]
    fn test_errors_when_no_configs_found() {
        let repo = TempRepo::new();
        let err = resolve_jobs(&repo.path, &parse(&[])).unwrap_err();
        assert!(err.to_string().contains("No codeowners.yaml found"));
    }

    #[test]
    fn test_errors_when_output_file_used_with_multiple_inputs() {
        let repo = TempRepo::new();
        let args = parse(&["a.yaml", "b.yaml", "-o", "CODEOWNERS"]);
        let err = resolve_jobs(&repo.path, &args).unwrap_err();
        assert!(err.to_string().contains("--output-file"));
    }

    #[test]
    fn test_errors_when_multiple_inputs_map_to_same_output() {
        let repo = TempRepo::new();
        repo.touch("sub/a.yaml");
        repo.touch("sub/b.yaml");
        let args = parse(&["sub/a.yaml", "sub/b.yaml"]);
        let err = resolve_jobs(&repo.path, &args).unwrap_err();
        assert!(err.to_string().contains("same output file"));
    }
}
