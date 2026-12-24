use std::ffi::OsString;

/// Environment variables that were read into the options of the same name in v1.9.0 or earlier.
///
/// Ignoring them could silently make s3rm delete more objects than before (e.g. without
/// `MAX_DELETE` or `FILTER_EXCLUDE_REGEX`), so they are rejected instead.
///
/// `AWS_CONFIG_FILE` and `AWS_SHARED_CREDENTIALS_FILE` are not included, because the AWS SDK still
/// reads them.
pub(super) const REMOVED_ENV_VARS: &[&str] = &[
    // Not read since v1.9.0.
    "DRY_RUN",
    "FORCE",
    "BATCH_SIZE",
    "IF_MATCH",
    // Read up to v1.9.0.
    "SHOW_NO_PROGRESS",
    "DELETE_ALL_VERSIONS",
    "MAX_DELETE",
    "KEEP_LATEST_ONLY",
    "FILTER_DELETE_MARKER_ONLY",
    "FILTER_INCLUDE_REGEX",
    "FILTER_EXCLUDE_REGEX",
    "FILTER_INCLUDE_CONTENT_TYPE_REGEX",
    "FILTER_EXCLUDE_CONTENT_TYPE_REGEX",
    "FILTER_INCLUDE_METADATA_REGEX",
    "FILTER_EXCLUDE_METADATA_REGEX",
    "FILTER_INCLUDE_TAG_REGEX",
    "FILTER_EXCLUDE_TAG_REGEX",
    "FILTER_MTIME_BEFORE",
    "FILTER_MTIME_AFTER",
    "FILTER_SMALLER_SIZE",
    "FILTER_LARGER_SIZE",
    "WARN_AS_ERROR",
    "MAX_KEYS",
    "AUTO_COMPLETE_SHELL",
    #[cfg(feature = "lua_support")]
    "FILTER_CALLBACK_LUA_SCRIPT",
    #[cfg(feature = "lua_support")]
    "EVENT_CALLBACK_LUA_SCRIPT",
    #[cfg(feature = "lua_support")]
    "ALLOW_LUA_OS_LIBRARY",
    #[cfg(feature = "lua_support")]
    "LUA_VM_MEMORY_LIMIT",
    #[cfg(feature = "lua_support")]
    "LUA_CALLBACK_TIMEOUT",
    #[cfg(feature = "lua_support")]
    "ALLOW_LUA_UNSAFE_VM",
];

/// Return an error if any removed environment variable is set, whatever its value is.
///
/// Values are not included in the error, because they may be sensitive.
pub(super) fn check_removed_env_vars(
    get_env: impl Fn(&str) -> Option<OsString>,
) -> Result<(), String> {
    let specified: Vec<String> = REMOVED_ENV_VARS
        .iter()
        .filter(|name| get_env(name).is_some())
        .map(|name| format!("  {name} ({})", option_name(name)))
        .collect();

    if specified.is_empty() {
        return Ok(());
    }

    Err(format!(
        "the following environment variables are no longer supported:\n{}\n\n\
         Unset them, and specify the options on the command line instead if needed.\n",
        specified.join("\n")
    ))
}

fn option_name(env_name: &str) -> String {
    format!("--{}", env_name.to_ascii_lowercase().replace('_', "-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::args::CLIArgs;
    use clap::CommandFactory;

    #[test]
    fn no_removed_env_var_is_accepted() {
        assert!(check_removed_env_vars(|_| None).is_ok());
    }

    #[test]
    fn each_removed_env_var_is_rejected_whatever_its_value_is() {
        for name in REMOVED_ENV_VARS {
            for value in ["true", "false", ""] {
                let error =
                    check_removed_env_vars(|env| (env == *name).then(|| OsString::from(value)))
                        .unwrap_err();
                assert!(
                    error.contains(&format!("  {name} ({})\n", option_name(name))),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn all_specified_env_vars_are_listed_without_values() {
        let error = check_removed_env_vars(|env| {
            ["MAX_DELETE", "FILTER_EXCLUDE_REGEX", "DRY_RUN"]
                .contains(&env)
                .then(|| OsString::from("secret-value"))
        })
        .unwrap_err();

        assert!(error.contains("MAX_DELETE (--max-delete)"), "{error}");
        assert!(
            error.contains("FILTER_EXCLUDE_REGEX (--filter-exclude-regex)"),
            "{error}"
        );
        assert!(error.contains("DRY_RUN (--dry-run)"), "{error}");
        assert!(!error.contains("secret-value"), "{error}");
    }

    // The error message tells the user to use these options.
    #[test]
    fn removed_env_vars_match_options_not_read_from_env() {
        let command = CLIArgs::command();
        for name in REMOVED_ENV_VARS {
            let option = option_name(name);
            let arg = command
                .get_arguments()
                .find(|arg| arg.get_long() == option.strip_prefix("--"))
                .unwrap_or_else(|| panic!("option {option} not found"));
            assert!(arg.get_env().is_none(), "{option} is read from {name}");
        }
    }

    // A variable that is no longer read must be rejected, not ignored.
    #[test]
    fn options_not_read_from_env_are_in_removed_env_vars() {
        // Never read from the environment, or still read by the AWS SDK. Add a new option that is
        // not read from the environment here.
        const EXCEPTIONS: [&str; 4] = [
            "verbose",
            "quiet",
            "aws-config-file",
            "aws-shared-credentials-file",
        ];

        for arg in CLIArgs::command().get_arguments() {
            let Some(long) = arg.get_long() else {
                continue;
            };
            if arg.get_env().is_some() || EXCEPTIONS.contains(&long) {
                continue;
            }
            let env_name = long.to_ascii_uppercase().replace('-', "_");
            assert!(
                REMOVED_ENV_VARS.contains(&env_name.as_str()),
                "{env_name} is ignored without an error"
            );
        }
    }
}
