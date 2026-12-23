use std::ffi::OsString;

/// Environment variables that were read into the options of the same name up to v1.9.0.
///
/// Ignoring them could silently make s3rm delete more objects than before (e.g. without
/// `MAX_DELETE` or `FILTER_EXCLUDE_REGEX`), so they are rejected instead.
///
/// `AWS_CONFIG_FILE` and `AWS_SHARED_CREDENTIALS_FILE` are not included, because the AWS SDK still
/// reads them.
pub(super) const REMOVED_ENV_VARS: &[&str] = &[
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
/// `DRY_RUN` and `IF_MATCH` have not been read since v1.9.0, and their names are generic. They are
/// rejected only if they are turned on and the option is not specified, because the user may then
/// expect a protection that is not there.
///
/// Values are not included in the error, because they may be sensitive.
pub(super) fn check_removed_env_vars(
    dry_run: bool,
    if_match: bool,
    get_env: impl Fn(&str) -> Option<OsString>,
) -> Result<(), String> {
    let removed = REMOVED_ENV_VARS
        .iter()
        .copied()
        .filter(|name| get_env(name).is_some());
    let missing_protections = [("DRY_RUN", dry_run), ("IF_MATCH", if_match)]
        .into_iter()
        .filter(|(name, is_specified)| {
            !is_specified && get_env(name).is_some_and(|value| is_turned_on(&value))
        })
        .map(|(name, _)| name);

    let specified: Vec<String> = removed
        .chain(missing_protections)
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

// The values clap treats as false for a flag, and an empty value, are off.
fn is_turned_on(value: &OsString) -> bool {
    let value = value.to_string_lossy().to_ascii_lowercase();
    !["", "false", "f", "no", "n", "off", "0"].contains(&value.as_str())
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
        assert!(check_removed_env_vars(false, false, |_| None).is_ok());
    }

    #[test]
    fn each_removed_env_var_is_rejected_whatever_its_value_is() {
        for name in REMOVED_ENV_VARS {
            for value in ["true", "false", ""] {
                let error = check_removed_env_vars(false, false, |env| {
                    (env == *name).then(|| OsString::from(value))
                })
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
        let error = check_removed_env_vars(false, false, |env| {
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

    #[test]
    fn dry_run_and_if_match_are_rejected_only_if_the_protection_is_missing() {
        let check = |dry_run, if_match, name: &str, value: &str| {
            check_removed_env_vars(dry_run, if_match, |env| {
                (env == name).then(|| OsString::from(value))
            })
        };

        for name in ["DRY_RUN", "IF_MATCH"] {
            let error = check(false, false, name, "true").unwrap_err();
            assert!(error.contains(&option_name(name)), "{error}");
            for value in ["", "false", "FALSE", "0", "off"] {
                assert!(check(false, false, name, value).is_ok(), "{name}={value}");
            }
        }

        assert!(check(true, false, "DRY_RUN", "true").is_ok());
        assert!(check(false, true, "IF_MATCH", "true").is_ok());
        // The other option does not provide the protection.
        assert!(check(false, true, "DRY_RUN", "true").is_err());
        assert!(check(true, false, "IF_MATCH", "true").is_err());
    }

    // The error message tells the user to use these options.
    #[test]
    fn removed_env_vars_match_options_not_read_from_env() {
        let command = CLIArgs::command();
        for name in REMOVED_ENV_VARS.iter().chain(&["DRY_RUN", "IF_MATCH"]) {
            let option = option_name(name);
            let arg = command
                .get_arguments()
                .find(|arg| arg.get_long() == option.strip_prefix("--"))
                .unwrap_or_else(|| panic!("option {option} not found"));
            assert!(arg.get_env().is_none(), "{option} is read from {name}");
        }
    }
}
