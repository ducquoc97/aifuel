use super::Provider;
use std::path::{Path, PathBuf};

pub(super) struct ResumeLast {
    pub(super) command_index: usize,
    pub(super) last_index: usize,
    pub(super) cwd: Option<PathBuf>,
    prompt_index: Option<usize>,
}

pub(super) fn resume_last(args: &[String]) -> Option<ResumeLast> {
    let value_options = Provider::Codex.spec().value_options.unwrap_or_default();
    let mut command_index = None;
    let mut last_index = None;
    let mut cwd = None;
    let mut index = 0;
    let mut image_ends_at_last = false;
    let mut positionals = Vec::new();
    let mut separator_index = None;

    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            separator_index = Some(index);
            if command_index.is_some() {
                positionals.extend(index + 1..args.len());
            }
            break;
        }
        if command_index.is_none() && arg == "resume" {
            command_index = Some(index);
            index += 1;
            continue;
        }
        if let Some((value, consumed)) = cd_value(args, index) {
            cwd = Some(value);
            index += consumed;
        } else if arg == "-i" || arg == "--image" {
            index += 1;
            while index < args.len() && (!args[index].starts_with('-') || args[index] == "-") {
                index += 1;
            }
            if command_index.is_some() && args.get(index).is_some_and(|arg| arg == "--last") {
                image_ends_at_last = true;
            }
        } else if value_option(arg, value_options) {
            index += 2;
        } else if arg == "--last" {
            if command_index.is_none() || last_index.replace(index).is_some() {
                return None;
            }
            index += 1;
        } else if matches!(arg, "--all" | "--include-non-interactive") {
            // These selectors have native Codex scopes that differ from the
            // default cwd and source filters used by the cross-account lookup.
            return None;
        } else if !arg.starts_with('-') && command_index.is_none() {
            return None;
        } else {
            if command_index.is_some() && (!arg.starts_with('-') || arg == "-") {
                positionals.push(index);
            }
            index += 1;
        }
    }
    let last = last_index?;
    let prompt_index = if image_ends_at_last {
        if positionals.len() > 1 {
            return None;
        }
        positionals.first().copied().filter(|&index| {
            index > last && separator_index.is_none_or(|separator| index < separator)
        })
    } else {
        None
    };
    Some(ResumeLast {
        command_index: command_index?,
        last_index: last,
        cwd,
        prompt_index,
    })
}

impl ResumeLast {
    pub(super) fn replace_with_thread_id(&self, args: &mut Vec<String>, thread_id: String) {
        let prompt = self.prompt_index.map(|index| args.remove(index));
        args.remove(self.last_index);
        if let Some(prompt) = prompt {
            args.insert(self.command_index + 1, prompt);
        }
        args.insert(self.command_index + 1, thread_id);
    }
}

pub(super) fn resolve_resume_cwd(
    cwd: Option<PathBuf>,
    current_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let Some(cwd) = cwd else {
        return current_dir
            .map(Path::to_path_buf)
            .ok_or_else(|| "could not determine current directory".to_owned());
    };
    let logical = if cwd.is_absolute() {
        cwd
    } else {
        current_dir
            .ok_or_else(|| "could not determine current directory".to_owned())?
            .join(cwd)
    };
    let canonical = std::fs::canonicalize(&logical)
        .map_err(|e| format!("could not resolve Codex working directory: {e}"))?;
    if logical.ancestors().any(|ancestor| {
        ancestor.parent().and_then(Path::parent).is_some()
            && std::fs::symlink_metadata(ancestor)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
    }) && canonical != logical
    {
        Ok(logical)
    } else {
        Ok(canonical)
    }
}

fn cd_value(args: &[String], index: usize) -> Option<(PathBuf, usize)> {
    let arg = args.get(index)?.as_str();
    if arg == "-C" || arg == "--cd" {
        return Some((PathBuf::from(args.get(index + 1)?), 2));
    }
    if let Some(value) = arg.strip_prefix("--cd=") {
        return Some((PathBuf::from(value), 1));
    }
    if let Some(value) = arg.strip_prefix("-C=") {
        return Some((PathBuf::from(value), 1));
    }
    if let Some(value) = arg.strip_prefix("-C").filter(|value| !value.is_empty()) {
        return Some((PathBuf::from(value), 1));
    }
    None
}

fn value_option(arg: &str, options: &[&str]) -> bool {
    options.contains(&arg) && !arg.contains('=')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn finds_last_resume_after_options_and_uses_its_working_directory() {
        let args = args(&[
            "--model",
            "gpt-5.4",
            "--no-alt-screen",
            "resume",
            "--cd",
            "../previous",
            "--last",
        ]);

        let found = resume_last(&args).unwrap();

        assert_eq!(found.command_index, 3);
        assert_eq!(found.last_index, 6);
        assert_eq!(found.cwd, Some(PathBuf::from("../previous")));
    }

    #[test]
    fn finds_working_directory_after_the_resume_prompt() {
        let args = args(&[
            "resume",
            "--last",
            "continue the previous conversation",
            "--cd",
            "../previous",
        ]);

        let found = resume_last(&args).unwrap();

        assert_eq!(found.command_index, 0);
        assert_eq!(found.last_index, 1);
        assert_eq!(found.cwd, Some(PathBuf::from("../previous")));
    }

    #[test]
    fn ignores_explicit_resume_ids_and_prompt_text() {
        assert!(resume_last(&args(&["resume", "00000000-0000-4000-8000-000000000001"]),).is_none());
        assert!(resume_last(&args(&["continue this prompt with resume --last"])).is_none());
    }

    #[test]
    fn does_not_treat_an_option_value_as_the_resume_subcommand() {
        assert!(resume_last(&args(&["--model", "resume", "--last"])).is_none());
        assert!(resume_last(&args(&["--cloud", "--env", "resume", "--last"])).is_none());
    }

    #[test]
    fn finds_resume_after_variadic_image_values() {
        let args = args(&[
            "--image",
            "first.png",
            "second.png",
            "--no-alt-screen",
            "resume",
            "--last",
        ]);

        let found = resume_last(&args).unwrap();

        assert_eq!(found.command_index, 4);
        assert_eq!(found.last_index, 5);
    }

    #[test]
    fn does_not_treat_a_resume_token_consumed_as_an_image_as_a_subcommand() {
        assert!(resume_last(&args(&["--image", "first.png", "resume", "--last"])).is_none());
    }

    #[test]
    fn finds_last_after_variadic_images_following_resume() {
        let args = args(&["resume", "--image", "first.png", "second.png", "--last"]);

        let found = resume_last(&args).unwrap();

        assert_eq!(found.command_index, 0);
        assert_eq!(found.last_index, 4);
    }

    #[test]
    fn preserves_native_resume_scope_selectors() {
        assert!(resume_last(&args(&["resume", "--all", "--last"])).is_none());
        assert!(resume_last(&args(&["resume", "--last", "--all"])).is_none());
        assert!(resume_last(&args(&["resume", "--include-non-interactive", "--last"])).is_none());
        assert!(resume_last(&args(&["resume", "--last", "--include-non-interactive"])).is_none());
    }

    #[test]
    fn replaces_last_with_id_immediately_after_resume() {
        let mut actual = args(&["resume", "prompt", "--image", "first.png", "--last"]);
        let found = resume_last(&actual).unwrap();

        found.replace_with_thread_id(&mut actual, "thread-id".to_owned());

        assert_eq!(
            actual,
            args(&["resume", "thread-id", "prompt", "--image", "first.png"])
        );
    }

    #[test]
    fn moves_prompt_before_variadic_images_when_last_terminated_them() {
        for option in ["--image", "-i"] {
            let mut actual = args(&[
                "resume",
                option,
                "first.png",
                "second.png",
                "--last",
                "continue here",
                "--model",
                "model",
                "--",
            ]);
            let found = resume_last(&actual).unwrap();
            found.replace_with_thread_id(&mut actual, "thread-id".to_owned());
            assert_eq!(
                actual,
                args(&[
                    "resume",
                    "thread-id",
                    "continue here",
                    option,
                    "first.png",
                    "second.png",
                    "--model",
                    "model",
                    "--"
                ])
            );
        }
        assert!(
            resume_last(&args(&[
                "resume",
                "--image",
                "first.png",
                "--last",
                "one",
                "two"
            ]))
            .is_none()
        );

        let mut standalone_dash = args(&["resume", "--image", "first.png", "--last", "-"]);
        let found = resume_last(&standalone_dash).unwrap();
        found.replace_with_thread_id(&mut standalone_dash, "thread-id".to_owned());
        assert_eq!(
            standalone_dash,
            args(&["resume", "thread-id", "-", "--image", "first.png"])
        );
    }

    #[test]
    fn preserves_separator_before_a_prompt_that_looks_like_an_option() {
        let mut actual = args(&["resume", "--image", "first.png", "--last", "--", "-prompt"]);
        let found = resume_last(&actual).unwrap();
        found.replace_with_thread_id(&mut actual, "thread-id".to_owned());
        assert_eq!(
            actual,
            args(&[
                "resume",
                "thread-id",
                "--image",
                "first.png",
                "--",
                "-prompt"
            ])
        );
    }

    #[test]
    fn resolves_equals_form_of_short_working_directory_option() {
        let found = resume_last(&args(&["-C=/tmp", "resume", "--last"])).unwrap();
        assert_eq!(
            resolve_resume_cwd(found.cwd, None).unwrap(),
            std::fs::canonicalize("/tmp").unwrap()
        );
    }

    #[test]
    fn explicit_working_directory_is_canonicalized_like_codex() {
        let base = std::env::temp_dir().join(format!(
            "aifuel-resume-cwd-canonicalize-{}",
            std::process::id()
        ));
        let directory = base.join("project");
        std::fs::create_dir_all(&directory).unwrap();
        let logical = base.join(".").join("project");

        let resolved = resolve_resume_cwd(Some(logical), None).unwrap();

        assert_eq!(resolved, std::fs::canonicalize(&directory).unwrap());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn explicit_working_directory_keeps_codex_logical_symlink_path() {
        let base =
            std::env::temp_dir().join(format!("aifuel-resume-cwd-symlink-{}", std::process::id()));
        let target = base.join("target");
        let logical = base.join("logical");
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, &logical).unwrap();

        let resolved = resolve_resume_cwd(Some(logical.clone()), None).unwrap();

        assert_eq!(resolved, logical);
        std::fs::remove_dir_all(base).unwrap();
    }
}
